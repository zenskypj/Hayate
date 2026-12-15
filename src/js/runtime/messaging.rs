//! `MessageChannel` / `MessagePort`. Ports deliver messages as tasks through
//! the mailbox shared with the realm that owns the peer endpoint, so a port can
//! be transferred to another frame and keep working there.

use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicU64, Ordering},
};

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    windows::{Mailbox, PortMessage, TransferredPort},
};

/// Endpoint ids are process-wide so that a transferred port can never collide
/// with an endpoint the receiving realm created itself.
static NEXT_ENDPOINT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub(super) struct PeerEndpoint {
    pub endpoint: u64,
    pub channel: Weak<Mutex<Mailbox>>,
}

#[derive(Clone)]
pub(super) struct Port {
    pub endpoint: u64,
    pub peer: Option<PeerEndpoint>,
    pub closed: bool,
}

#[derive(Default)]
pub(super) struct Transfers {
    pub(super) buffers: Vec<ObjectId>,
    pub(super) ports: Vec<ObjectId>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Channel,
    Post,
    Start,
    Close,
}

pub(super) fn next_endpoint() -> u64 {
    NEXT_ENDPOINT.fetch_add(1, Ordering::Relaxed)
}

impl Realm {
    pub(super) fn install_messaging(&mut self) {
        if let Some(prototype) = self.intrinsics.message_port_prototype {
            self.chain_message_port(prototype);
            return;
        }
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.intrinsics.message_port_prototype = Some(prototype);
        self.chain_message_port(prototype);
        for (name, method) in [
            ("postMessage", Method::Post),
            ("start", Method::Start),
            ("close", Method::Close),
        ] {
            let function = self.function_builtin(name, 1, Native::Message(method));
            self.install_builtin_method(prototype, name, function);
        }
        self.objects[prototype.0]
            .properties
            .insert("onmessage".into(), Value::Null);
        self.objects[prototype.0]
            .properties
            .insert("onmessageerror".into(), Value::Null);
        let port = self.function_builtin("MessagePort", 0, Native::Message(Method::Start));
        self.link_constructor(port, prototype);
        self.define_global("MessagePort", port);
        let constructor =
            self.function_builtin("MessageChannel", 0, Native::Message(Method::Channel));
        self.link_constructor(constructor, prototype);
        self.define_global("MessageChannel", constructor);
    }

    fn chain_message_port(&mut self, prototype: ObjectId) {
        let Some(target) = self.scopes[0]
            .bindings
            .get("EventTarget")
            .and_then(|binding| binding.value.clone())
        else {
            return;
        };
        let Value::Object(target) = target else {
            return;
        };
        let target_prototype = self.read_property(&Value::Object(target), &"prototype".into());
        if let Ok(Value::Object(target_prototype)) = target_prototype {
            self.objects[prototype.0].prototype = Some(target_prototype);
        }
    }

    fn new_port(&mut self, peer: Option<PeerEndpoint>) -> RuntimeResult<ObjectId> {
        let endpoint = next_endpoint();
        let object = self.object(ObjectKind::EventTarget)?;
        self.objects[object.0].prototype = self.intrinsics.message_port_prototype;
        self.message_ports.insert(
            object,
            Port {
                endpoint,
                peer,
                closed: false,
            },
        );
        self.message_endpoints.insert(endpoint, object);
        Ok(object)
    }

    pub(super) fn messaging_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Channel => {
                let mailbox = Arc::downgrade(&self.windows.own);
                let first = self.new_port(Some(PeerEndpoint {
                    endpoint: 0,
                    channel: mailbox.clone(),
                }))?;
                let second = self.new_port(Some(PeerEndpoint {
                    endpoint: 0,
                    channel: mailbox,
                }))?;
                let first_endpoint = self.message_ports[&first].endpoint;
                let second_endpoint = self.message_ports[&second].endpoint;
                if let Some(port) = self.message_ports.get_mut(&first)
                    && let Some(peer) = port.peer.as_mut()
                {
                    peer.endpoint = second_endpoint;
                }
                if let Some(port) = self.message_ports.get_mut(&second)
                    && let Some(peer) = port.peer.as_mut()
                {
                    peer.endpoint = first_endpoint;
                }
                let channel = self.object(ObjectKind::Ordinary)?;
                self.set_property(channel, "port1".into(), Value::Object(first))?;
                self.set_property(channel, "port2".into(), Value::Object(second))?;
                Ok(Value::Object(channel))
            }
            Method::Post => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "not a MessagePort").into());
                };
                let Some(port) = self.message_ports.get(&id).cloned() else {
                    return Err(Error::new(ErrorKind::Type, "not a MessagePort").into());
                };
                if port.closed {
                    return Ok(Value::Undefined);
                }
                let Some(peer) = port.peer.clone() else {
                    return Ok(Value::Undefined);
                };
                let mut arguments = arguments.into_iter();
                let data = arguments.next().unwrap_or(Value::Undefined);
                let transfer = arguments.next().unwrap_or(Value::Undefined);
                let transfer = self.transfer_sequence(transfer)?;
                let prepared = self.prepare_transfers(&transfer)?;
                if prepared.ports.contains(&id) {
                    return Err(
                        self.clone_error("A port cannot transfer itself through its own message")?
                    );
                }
                let mailboxes = peer.channel.upgrade();
                if self.trace_enabled {
                    let text = self.describe(&data);
                    let text: String = text.chars().take(100).collect();
                    let local = peer
                        .channel
                        .upgrade()
                        .is_some_and(|channel| Arc::ptr_eq(&channel, &self.windows.own));
                    eprintln!(
                        "KAZE_PORT send endpoint={} local={local} {text}",
                        peer.endpoint
                    );
                }
                let data = super::structured_clone::Graph::capture_with_ports(
                    self,
                    data,
                    super::worker::MAX_BYTES,
                    &prepared.ports,
                )?;
                let ports = self.commit_transfers(prepared, mailboxes.as_ref())?;
                let channel = mailboxes.is_some();
                let mut queued = false;
                if let Some(mailbox_arc) = mailboxes {
                    let target = Arc::as_ptr(&mailbox_arc) as usize;
                    if let Ok(mut mailbox) = mailbox_arc.lock()
                        && mailbox.active
                        && mailbox.port_queue.len() < super::windows::MAX_QUEUED_MESSAGES
                        && mailbox
                            .port_queue
                            .iter()
                            .map(|item| item.data.bytes)
                            .sum::<usize>()
                            <= super::worker::MAX_BYTES - data.bytes
                    {
                        if self.trace_enabled {
                            eprintln!(
                                "KAZE_PORT post local={} peer={} queued={} target={target:#x}",
                                port.endpoint,
                                peer.endpoint,
                                mailbox.port_queue.len()
                            );
                        }
                        let sequence = mailbox.stamp();
                        mailbox.port_queue.push_back(PortMessage {
                            sequence,
                            endpoint: peer.endpoint,
                            data,
                            ports,
                            source: Arc::downgrade(&self.windows.own),
                        });
                        queued = true;
                    }
                }
                if self.trace_enabled && !queued {
                    eprintln!(
                        "KAZE_PORT drop local={} peer={} channel={channel}",
                        port.endpoint, peer.endpoint
                    );
                }
                Ok(Value::Undefined)
            }
            Method::Start => Ok(Value::Undefined),
            Method::Close => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "not a MessagePort").into());
                };
                if let Some(port) = self.message_ports.remove(&id) {
                    self.message_endpoints.remove(&port.endpoint);
                }
                Ok(Value::Undefined)
            }
        }
    }

    /// Validate the complete transfer sequence before reading message getters.
    /// The returned ids do not change ownership until commit_transfers.
    pub(super) fn prepare_transfers(&mut self, transfer: &Value) -> RuntimeResult<Transfers> {
        if transfer.nullish() {
            return Ok(Transfers::default());
        }
        let mut iterator = self.iterate(transfer.clone())?;
        let mut seen = std::collections::HashSet::new();
        let mut prepared = Transfers::default();
        while let Some(item) = iterator.next(self)? {
            let Value::Object(id) = item else {
                return Err(self.clone_error("A transfer item is not transferable")?);
            };
            if seen.len() >= 4096 || !seen.insert(id) {
                return Err(
                    self.clone_error("A transfer item is repeated or the list is too large")?
                );
            }
            if self.buffer_attached(id) {
                prepared.buffers.push(id);
            } else if self.message_ports.get(&id).is_some_and(|port| !port.closed) {
                prepared.ports.push(id);
            } else {
                return Err(self.clone_error("A transfer item is invalid or detached")?);
            }
        }
        Ok(prepared)
    }

    pub(super) fn transfer_sequence(&mut self, options: Value) -> RuntimeResult<Value> {
        if !matches!(options, Value::Object(_)) {
            return Ok(options);
        }
        let iterator = self.read_property(
            &options,
            &self.symbol_key(super::symbols::WellKnown::Iterator),
        )?;
        if iterator != Value::Undefined {
            Ok(options)
        } else {
            self.read_property(&options, &"transfer".into())
        }
    }

    pub(super) fn commit_transfers(
        &mut self,
        prepared: Transfers,
        target: Option<&Arc<Mutex<Mailbox>>>,
    ) -> RuntimeResult<Vec<TransferredPort>> {
        // A getter can run another postMessage. Revalidate everything before
        // changing either buffers or port ownership.
        if prepared
            .ports
            .iter()
            .any(|id| !self.message_ports.get(id).is_some_and(|port| !port.closed))
        {
            return Err(self.clone_error("A port was detached during serialization")?);
        }
        self.commit_buffer_transfers(&prepared.buffers)?;
        let mut transferred = Vec::with_capacity(prepared.ports.len());
        for id in prepared.ports {
            let port = self.message_ports.remove(&id).unwrap();
            self.message_endpoints.remove(&port.endpoint);
            let Some(peer) = port.peer else {
                continue;
            };
            if peer
                .channel
                .upgrade()
                .is_some_and(|channel| Arc::ptr_eq(&channel, &self.windows.own))
                && let Some(local) = self.message_endpoints.get(&peer.endpoint).copied()
                && let Some(local_port) = self.message_ports.get_mut(&local)
            {
                local_port.peer = Some(PeerEndpoint {
                    endpoint: port.endpoint,
                    channel: target.map_or_else(Weak::new, Arc::downgrade),
                });
            }
            transferred.push(TransferredPort {
                endpoint: port.endpoint,
                peer: peer.endpoint,
            });
        }
        Ok(transferred)
    }

    /// Installs newly received endpoints before deserializing references to them.
    pub(super) fn attach_transferred_ports(
        &mut self,
        transferred: &[TransferredPort],
        source: &Weak<Mutex<Mailbox>>,
    ) -> RuntimeResult<Value> {
        let mut values = Vec::with_capacity(transferred.len());
        let arriving = transferred
            .iter()
            .map(|port| port.endpoint)
            .collect::<std::collections::HashSet<_>>();
        for transferred in transferred {
            let object = self.object(ObjectKind::EventTarget)?;
            self.objects[object.0].prototype = self.intrinsics.message_port_prototype;
            self.message_ports.insert(
                object,
                Port {
                    endpoint: transferred.endpoint,
                    peer: Some(PeerEndpoint {
                        endpoint: transferred.peer,
                        channel: if arriving.contains(&transferred.peer) {
                            Arc::downgrade(&self.windows.own)
                        } else {
                            source.clone()
                        },
                    }),
                    closed: false,
                },
            );
            self.message_endpoints.insert(transferred.endpoint, object);
            if self.trace_enabled {
                eprintln!(
                    "KAZE_PORT attach endpoint={} peer={}",
                    transferred.endpoint, transferred.peer
                );
            }
            values.push(Value::Object(object));
        }
        self.array_values(values.into_iter())
    }

    pub(super) fn has_pending_port_messages(&self) -> bool {
        self.windows
            .own
            .lock()
            .map(|mailbox| !mailbox.port_queue.is_empty())
            .unwrap_or(false)
    }

    pub(super) fn poll_port_messages(&mut self) -> bool {
        let message = {
            let Ok(mut mailbox) = self.windows.own.lock() else {
                return false;
            };
            mailbox.port_queue.pop_front()
        };
        let Some(message) = message else {
            return false;
        };
        let Some(port) = self.message_endpoints.get(&message.endpoint).copied() else {
            if self.trace_enabled {
                eprintln!("KAZE_PORT drop endpoint={} (no port)", message.endpoint);
            }
            return true;
        };
        if self.trace_enabled {
            eprintln!(
                "KAZE_PORT deliver endpoint={} port={} realm={:#x}",
                message.endpoint,
                port.0,
                Arc::as_ptr(&self.windows.own) as usize
            );
        }
        // A queued port message is a new task, independent of the sender
        // and of the preceding script in this realm.
        self.reset_budget();
        self.cap_task_budget();
        let result = (|| {
            let ports = self.attach_transferred_ports(&message.ports, &message.source)?;
            let data = self.unpack(message.data)?;
            if self.trace_enabled {
                let text = self.describe(&data);
                let text: String = text.chars().take(120).collect();
                eprintln!("KAZE_PORT data endpoint={} {text}", message.endpoint);
            }
            self.fire_event(
                port,
                "message",
                false,
                None,
                &[("data", data), ("ports", ports)],
                true,
            );
            Ok(())
        })();
        if let Err(fault) = result {
            let error = self.public_error(fault);
            self.dom.as_mut().unwrap().errors.push(error);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::{Limits, ScriptPage};

    #[test]
    fn port_delivery_has_a_fresh_budget_and_accepts_large_messages() {
        let mut page = ScriptPage::parse("", Limits::default());
        page.evaluate(
            r#"
            let received = 0;
            const pipe = new MessageChannel();
            pipe.port1.onmessage = e => received = e.data.length;
            pipe.port2.postMessage("a".repeat(50000));
        "#,
        )
        .unwrap();
        page.realm.steps = 0;
        assert!(page.poll_timer());
        assert_eq!(page.evaluate("received").unwrap(), Value::Number(50000.0));
    }

    #[test]
    fn structured_clone_transferred_channel_endpoints_remain_entangled_in_the_receiver() {
        let mut sender = ScriptPage::parse("", Limits::default());
        let mut receiver = ScriptPage::parse("", Limits::default());
        let value = sender
            .evaluate("const channel = new MessageChannel(); [channel.port1, channel.port2]")
            .unwrap();
        let prepared = sender.realm.prepare_transfers(&value).unwrap();
        let graph = super::super::structured_clone::Graph::capture_with_ports(
            &mut sender.realm,
            value,
            32768,
            &prepared.ports,
        )
        .unwrap();
        let ports = sender
            .realm
            .commit_transfers(prepared, Some(&receiver.realm.windows.own))
            .unwrap();
        receiver
            .realm
            .attach_transferred_ports(&ports, &Arc::downgrade(&sender.realm.windows.own))
            .unwrap();
        let copied = graph.restore(&mut receiver.realm).unwrap();
        receiver
            .realm
            .set_property(ObjectId::GLOBAL, "ports".into(), copied)
            .unwrap();
        receiver.evaluate("let received = false; ports[1].onmessage = event => received = event.data === 'ok'; ports[0].postMessage('ok');").unwrap();
        receiver.poll_timer();
        assert_eq!(receiver.evaluate("received").unwrap(), Value::Boolean(true));
    }
}

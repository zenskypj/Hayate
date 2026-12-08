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
        if let Some(prototype) = self.message_port_prototype {
            self.chain_message_port(prototype);
            return;
        }
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.message_port_prototype = Some(prototype);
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
        self.objects[object.0].prototype = self.message_port_prototype;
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
                let mailboxes = peer.channel.upgrade();
                let ports = self.detach_transferred_ports(&transfer, mailboxes.as_ref())?;
                let data = self.packet(
                    data,
                    &mut std::collections::HashSet::new(),
                    &mut super::worker::MAX_BYTES.min(32768),
                    0,
                )?;
                let channel = mailboxes.is_some();
                let mut queued = false;
                if let Some(mailbox_arc) = mailboxes {
                    let target = Arc::as_ptr(&mailbox_arc) as usize;
                    if let Ok(mut mailbox) = mailbox_arc.lock()
                        && mailbox.active
                        && mailbox.port_queue.len() < super::windows::MAX_QUEUED_MESSAGES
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

    /// Removes the transferred ports from this realm and returns their
    /// endpoints, rewiring the peers that stay behind.
    pub(super) fn detach_transferred_ports(
        &mut self,
        transfer: &Value,
        target: Option<&Arc<Mutex<Mailbox>>>,
    ) -> RuntimeResult<Vec<TransferredPort>> {
        if transfer.nullish() {
            return Ok(Vec::new());
        }
        let length = self.read_property(transfer, &"length".into())?;
        let Value::Number(length) = length else {
            return Err(Error::new(ErrorKind::Type, "transfer is not a list").into());
        };
        let mut seen = std::collections::HashSet::new();
        let mut transferred = Vec::new();
        for index in 0..(length as usize).min(super::windows::MAX_QUEUED_MESSAGES) {
            let item = self.read_property(transfer, &index.to_string().as_str().into())?;
            let Value::Object(id) = item else {
                return Err(Error::new(
                    ErrorKind::Type,
                    "transfer item is not a MessagePort",
                )
                .into());
            };
            let Some(port) = self.message_ports.get(&id).cloned() else {
                return Err(Error::new(
                    ErrorKind::Type,
                    "transfer item is not a MessagePort",
                )
                .into());
            };
            if port.closed || !seen.insert(port.endpoint) {
                return Err(Error::new(
                    ErrorKind::Type,
                    "MessagePort is already detached or transferred twice",
                )
                .into());
            }
            self.message_ports.remove(&id);
            self.message_endpoints.remove(&port.endpoint);
            if self.trace_enabled {
                eprintln!(
                    "KAZE_PORT detach endpoint={} peer={} target={}",
                    port.endpoint,
                    port.peer.as_ref().map_or(0, |peer| peer.endpoint),
                    target.is_some()
                );
            }
            let Some(peer) = port.peer.clone() else {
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

    /// Creates the local objects for ports that arrived with a message.
    pub(super) fn attach_transferred_ports(
        &mut self,
        transferred: &[TransferredPort],
        source: &Weak<Mutex<Mailbox>>,
    ) -> RuntimeResult<Value> {
        let mut values = Vec::with_capacity(transferred.len());
        for transferred in transferred {
            let object = self.object(ObjectKind::EventTarget)?;
            self.objects[object.0].prototype = self.message_port_prototype;
            self.message_ports.insert(
                object,
                Port {
                    endpoint: transferred.endpoint,
                    peer: Some(PeerEndpoint {
                        endpoint: transferred.peer,
                        channel: source.clone(),
                    }),
                    closed: false,
                },
            );
            self.message_endpoints
                .insert(transferred.endpoint, object);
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
        let result = (|| {
            let data = self.unpack(message.data)?;
            let ports = self.attach_transferred_ports(&message.ports, &message.source)?;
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
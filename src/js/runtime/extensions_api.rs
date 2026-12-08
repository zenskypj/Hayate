use super::{
    Error, ErrorKind, JsString, Native, ObjectKind, Realm, RuntimeResult, Value, json, promises,
};
use crate::extensions::storage::{Local, Operation};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Manifest,
    Url,
    PlatformInfo,
}

impl Realm {
    pub fn extension_context(&mut self, id: &str, manifest: &str) {
        self.extension_context_with_storage(id, manifest, None);
    }

    pub(crate) fn extension_context_with_storage(
        &mut self,
        id: &str,
        manifest: &str,
        backend: Option<Local>,
    ) {
        let api = self.builtin(ObjectKind::Ordinary);
        let runtime = self.builtin(ObjectKind::Ordinary);
        self.objects[api.0]
            .properties
            .insert("runtime".into(), Value::Object(runtime));
        for (name, method) in [
            ("getManifest", Method::Manifest),
            ("getURL", Method::Url),
            ("getPlatformInfo", Method::PlatformInfo),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::ExtensionRuntime(method)));
            self.install_builtin_method(runtime, name, function);
        }
        self.objects[runtime.0]
            .properties
            .insert("id".into(), Value::String(id.into()));
        self.objects[runtime.0].descriptors.insert(
            "id".into(),
            super::properties::Attributes::data(false, true, false),
        );
        self.extension = Some((id.into(), manifest.into()));
        self.define_global("browser", api);
        self.define_global("chrome", api);
        if let Some(backend) = backend {
            self.install_extension_storage(api, backend);
        }
    }

    fn install_extension_storage(&mut self, api: super::ObjectId, backend: Local) {
        let storage = self.builtin(ObjectKind::Ordinary);
        let local = self.builtin(ObjectKind::Ordinary);
        self.objects[api.0]
            .properties
            .insert("storage".into(), Value::Object(storage));
        self.objects[storage.0]
            .properties
            .insert("local".into(), Value::Object(local));
        for (name, operation) in [
            ("get", Operation::Get),
            ("set", Operation::Set),
            ("remove", Operation::Remove),
            ("clear", Operation::Clear),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::ExtensionStorage(operation)));
            self.install_builtin_method(local, name, function);
        }
        self.extension_storage = Some(backend);
    }

    pub(super) fn extension_storage(
        &mut self,
        operation: Operation,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let mut input = arguments.next().unwrap_or(Value::Undefined);
        let callback =
            if self.callable(&input) && matches!(operation, Operation::Get | Operation::Clear) {
                std::mem::replace(&mut input, Value::Undefined)
            } else {
                arguments.next().unwrap_or(Value::Undefined)
            };
        if callback != Value::Undefined && !self.callable(&callback) {
            return Err(
                Error::new(ErrorKind::Type, "storage.local callback must be callable").into(),
            );
        }
        let result = (|| {
            let input = if input == Value::Undefined || matches!(operation, Operation::Clear) {
                serde_json::Value::Null
            } else {
                let Value::String(text) = self.json_native(json::Method::Stringify, vec![input])?
                else {
                    return Err(
                        Error::new(ErrorKind::Type, "Invalid storage.local argument").into(),
                    );
                };
                serde_json::from_str(&text.to_string_lossy()).map_err(|_| {
                    Error::new(ErrorKind::Type, "Invalid storage.local JSON argument")
                })?
            };
            let backend = self
                .extension_storage
                .as_ref()
                .ok_or_else(|| Error::new(ErrorKind::Type, "Extension storage is unavailable"))?;
            let result = backend
                .run(operation, input)
                .map_err(|message| Error::new(ErrorKind::Type, message))?;
            if let Some(value) = result {
                self.json_native(
                    json::Method::Parse,
                    vec![Value::String(value.to_string().as_str().into())],
                )
            } else {
                Ok(Value::Undefined)
            }
        })();
        let succeeded = result.is_ok();
        let promise = self.host_promise()?;
        self.settle_host_promise(promise, result)?;
        if succeeded && callback != Value::Undefined {
            self.promise_native(
                promises::Method::Then,
                Value::Object(promise),
                vec![callback],
            )?;
            Ok(Value::Undefined)
        } else {
            Ok(Value::Object(promise))
        }
    }

    pub(super) fn extension_runtime(
        &mut self,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Some((id, manifest)) = &self.extension else {
            return Err(Error::new(ErrorKind::Type, "extension runtime is unavailable").into());
        };
        match method {
            Method::Manifest => {
                self.json_native(json::Method::Parse, vec![Value::String(manifest.clone())])
            }
            Method::PlatformInfo => {
                let callback = arguments.into_iter().next().unwrap_or(Value::Undefined);
                if callback != Value::Undefined && !self.callable(&callback) {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "getPlatformInfo callback must be callable",
                    )
                    .into());
                }
                let platform = self.object(ObjectKind::Ordinary)?;
                let os = match std::env::consts::OS {
                    "windows" => "win",
                    "macos" => "mac",
                    other => other,
                };
                let arch = match std::env::consts::ARCH {
                    "aarch64" => "arm64",
                    "x86" => "x86-32",
                    "x86_64" => "x86-64",
                    other => other,
                };
                for (name, value) in [("os", os), ("arch", arch)] {
                    self.set_property(platform, name.into(), Value::String(value.into()))?;
                }
                let promise = self.host_promise()?;
                self.settle_host_promise(promise, Ok(Value::Object(platform)))?;
                if callback == Value::Undefined {
                    Ok(Value::Object(promise))
                } else {
                    self.promise_native(
                        promises::Method::Then,
                        Value::Object(promise),
                        vec![callback],
                    )?;
                    Ok(Value::Undefined)
                }
            }
            Method::Url => {
                let id = id.to_string_lossy();
                let host = if id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                {
                    id
                } else {
                    let digest = format!("{:x}", Sha256::digest(id.as_bytes()));
                    digest[..32].to_owned()
                };
                let input = arguments
                    .into_iter()
                    .next()
                    .ok_or_else(|| Error::new(ErrorKind::Type, "getURL requires a path"))?;
                let path = self.as_string(input)?.to_string_lossy();
                self.charge(1 + path.len())?;
                let url = url::Url::parse(&format!(
                    "kaze-extension://{host}/{}",
                    path.trim_start_matches('/')
                ))
                .map_err(|_| Error::new(ErrorKind::Type, "invalid extension resource URL"))?;
                Ok(Value::String(JsString::from(url.as_str())))
            }
        }
    }
}

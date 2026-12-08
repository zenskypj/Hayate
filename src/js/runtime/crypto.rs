use sha2::{Digest, Sha256, Sha384, Sha512};

use super::{Error, ErrorKind, Fault, Native, ObjectKind, Realm, RuntimeResult, Value};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    RandomUuid,
    GetRandomValues,
    Digest,
    ImportKey,
    ExportKey,
    GenerateKey,
    Encrypt,
    Decrypt,
    Sign,
    Verify,
    DeriveBits,
    DeriveKey,
}

#[derive(Clone, Debug)]
pub(super) struct CryptoKey {
    pub algorithm: String,
    pub hash: Option<String>,
    pub bytes: Vec<u8>,
    pub extractable: bool,
    pub usages: Vec<String>,
}

impl Realm {
    pub(super) fn install_crypto(&mut self) {
        let crypto = self.builtin(ObjectKind::Ordinary);
        let subtle = self.builtin(ObjectKind::Ordinary);
        self.define_global("crypto", crypto);
        self.install_builtin_method(crypto, "subtle", subtle);
        for (owner, name, length, method) in [
            (crypto, "randomUUID", 0, Method::RandomUuid),
            (crypto, "getRandomValues", 1, Method::GetRandomValues),
            (subtle, "digest", 2, Method::Digest),
            (subtle, "importKey", 5, Method::ImportKey),
            (subtle, "exportKey", 2, Method::ExportKey),
            (subtle, "generateKey", 3, Method::GenerateKey),
            (subtle, "encrypt", 3, Method::Encrypt),
            (subtle, "decrypt", 3, Method::Decrypt),
            (subtle, "sign", 3, Method::Sign),
            (subtle, "verify", 4, Method::Verify),
            (subtle, "deriveBits", 3, Method::DeriveBits),
            (subtle, "deriveKey", 5, Method::DeriveKey),
        ] {
            let function = self.function_builtin(name, length, Native::Crypto(method));
            self.install_builtin_method(owner, name, function);
        }
    }

    pub(super) fn crypto_native(
        &mut self,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::RandomUuid => {
                let mut data = [0_u8; 16];
                if getrandom::getrandom(&mut data).is_err() {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "random number generation failed".into(),
                    )?));
                }
                data[6] = (data[6] & 0x0f) | 0x40;
                data[8] = (data[8] & 0x3f) | 0x80;
                let mut result = String::with_capacity(36);
                use std::fmt::Write;
                for (index, byte) in data.into_iter().enumerate() {
                    if matches!(index, 4 | 6 | 8 | 10) {
                        result.push('-');
                    }
                    write!(result, "{byte:02x}").unwrap();
                }
                Ok(Value::String(result.as_str().into()))
            }
            Method::GetRandomValues => {
                let Some(Value::Object(id)) = arguments.first() else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "getRandomValues requires an integer typed array",
                    )
                    .into());
                };
                let ObjectKind::TypedArray(view) = self.objects[id.0].kind else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "getRandomValues requires an integer typed array",
                    )
                    .into());
                };
                if !view.element.integer() {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "getRandomValues requires an integer typed array",
                    )
                    .into());
                }
                if view.byte_length() > 65_536 {
                    let error = self.dom_exception(
                        "QuotaExceededError".into(),
                        "getRandomValues accepts at most 65,536 bytes".into(),
                    )?;
                    return Err(Fault::Throw(error));
                }
                self.charge(1 + view.byte_length() / 8)?;
                if getrandom::getrandom(self.byte_view_mut(view)).is_err() {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "random number generation failed".into(),
                    )?));
                }
                Ok(Value::Object(*id))
            }
            Method::Digest => {
                let promise = self.host_promise()?;
                let result = self.digest_bytes(arguments);
                self.settle_host_promise(promise, result)?;
                Ok(Value::Object(promise))
            }
            method => {
                let promise = self.host_promise()?;
                let result = self.subtle_bytes_method(method, arguments);
                self.settle_host_promise(promise, result)?;
                Ok(Value::Object(promise))
            }
        }
    }

    fn digest_bytes(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let [algorithm, Value::Object(data), ..] = arguments.as_slice() else {
            return Err(Error::new(
                ErrorKind::Type,
                "digest requires a hash algorithm and a BufferSource",
            )
            .into());
        };
        let algorithm = if matches!(algorithm, Value::Object(_)) {
            self.read_property(algorithm, &"name".into())?
        } else {
            algorithm.clone()
        };
        let algorithm = self.as_string(algorithm)?.to_string_lossy();
        let length = self
            .buffer_source(*data)
            .ok_or_else(|| Error::new(ErrorKind::Type, "digest requires a BufferSource"))?
            .len();
        self.charge(1 + length / 8)?;
        let data = self.buffer_source(*data).unwrap();
        let bytes = match algorithm.to_ascii_uppercase().as_str() {
            "SHA-1" => ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, data)
                .as_ref()
                .to_vec(),
            "SHA-256" => Sha256::digest(data).to_vec(),
            "SHA-384" => Sha384::digest(data).to_vec(),
            "SHA-512" => Sha512::digest(data).to_vec(),
            _ => {
                return Err(Fault::Throw(self.dom_exception(
                    "NotSupportedError".into(),
                    "unsupported digest algorithm".into(),
                )?));
            }
        };
        self.array_buffer(bytes).map(Value::Object)
    }
}

impl Realm {
    /// Reads `{ name, hash, length, iv, salt, iterations, tagLength,
    /// additionalData }` from an algorithm argument. `name` is returned
    /// upper-cased so comparisons ignore the spec's case handling rules.
    fn subtle_algorithm(&mut self, value: &Value) -> RuntimeResult<SubtleAlgorithm> {
        let (name, object) = match value {
            Value::Object(_) => {
                let name = self.read_property(value, &"name".into())?;
                (name, Some(value.clone()))
            }
            value => (value.clone(), None),
        };
        let name = self.as_string(name)?.to_string_lossy().to_ascii_uppercase();
        let mut algorithm = SubtleAlgorithm {
            name,
            ..SubtleAlgorithm::default()
        };
        let Some(object) = object else {
            return Ok(algorithm);
        };
        if let Ok(hash) = self.read_property(&object, &"hash".into())
            && !hash.nullish()
        {
            let hash = match hash {
                Value::Object(_) => self.read_property(&hash, &"name".into())?,
                hash => hash,
            };
            algorithm.hash = Some(self.as_string(hash)?.to_string_lossy().to_ascii_uppercase());
        }
        for (name, target) in [
            ("length", &mut algorithm.length),
        ] {
            if let Ok(value) = self.read_property(&object, &name.into())
                && !value.nullish()
                && !matches!(value, Value::Object(_))
            {
                *target = Some(self.as_number(value)?);
            }
        }
        if let Ok(value) = self.read_property(&object, &"iterations".into())
            && !value.nullish()
        {
            algorithm.iterations = Some(self.as_number(value)?.max(0.0) as u32);
        }
        if let Ok(value) = self.read_property(&object, &"tagLength".into())
            && !value.nullish()
        {
            algorithm.tag_length = Some(self.as_number(value)?.max(0.0) as u32);
        }
        for (name, target) in [
            ("iv", &mut algorithm.iv),
            ("salt", &mut algorithm.salt),
            ("additionalData", &mut algorithm.additional_data),
        ] {
            if let Ok(value) = self.read_property(&object, &name.into())
                && let Value::Object(id) = value
                && let Some(bytes) = self.buffer_source(id)
            {
                *target = Some(bytes.to_vec());
            }
        }
        Ok(algorithm)
    }

    fn crypto_key(&self, value: &Value) -> Option<&CryptoKey> {
        let Value::Object(id) = value else {
            return None;
        };
        match &self.objects[id.0].kind {
            ObjectKind::CryptoKey(key) => Some(key),
            _ => None,
        }
    }

    fn remember_crypto_key(
        &mut self,
        algorithm: &str,
        hash: Option<String>,
        bytes: Vec<u8>,
        extractable: bool,
        usages: Vec<String>,
    ) -> RuntimeResult<Value> {
        let id = self.object(ObjectKind::CryptoKey(Box::new(CryptoKey {
            algorithm: algorithm.to_owned(),
            hash: hash.clone(),
            bytes,
            extractable,
            usages: usages.clone(),
        })))?;
        self.set_property(id, "type".into(), Value::String("secret".into()))?;
        self.set_property(id, "extractable".into(), Value::Boolean(extractable))?;
        let details = self.object(ObjectKind::Ordinary)?;
        self.set_property(details, "name".into(), Value::String(algorithm.into()))?;
        if let Some(hash) = &hash {
            let digest = self.object(ObjectKind::Ordinary)?;
            self.set_property(digest, "name".into(), Value::String(hash.as_str().into()))?;
            self.set_property(details, "hash".into(), Value::Object(digest))?;
        }
        self.set_property(id, "algorithm".into(), Value::Object(details))?;
        let usages = self.array_values(
            usages
                .into_iter()
                .map(|usage| Value::String(usage.as_str().into())),
        )?;
        self.set_property(id, "usages".into(), usages)?;
        Ok(Value::Object(id))
    }

    fn subtle_bytes_method(
        &mut self,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::ImportKey => {
                let format = self.as_string(argument(0))?.to_string_lossy();
                let algorithm = self.subtle_algorithm(&argument(2))?;
                let extractable = argument(3).truthy();
                let mut usages = Vec::new();
                if let Value::Object(usages_object) = argument(4) {
                    let length = self.array_like_length(usages_object)?;
                    for index in 0..length {
                        let item = self.read_property(
                            &argument(4),
                            &index.to_string().as_str().into(),
                        )?;
                        usages.push(self.as_string(item)?.to_string_lossy());
                    }
                }
                let bytes = match format.as_str() {
                    "raw" => {
                        let Value::Object(id) = argument(1) else {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "importKey requires a BufferSource",
                            )
                            .into());
                        };
                        self.buffer_source(id)
                            .ok_or_else(|| {
                                Error::new(ErrorKind::Type, "importKey requires a BufferSource")
                            })?
                            .to_vec()
                    }
                    "jwk" => {
                        let jwk = argument(1);
                        let secret = self.read_property(&jwk, &"k".into())?;
                        if secret.nullish() {
                            return Err(Fault::Throw(self.dom_exception(
                                "DataError".into(),
                                "JWK has no symmetric key material".into(),
                            )?));
                        }
                        base64_url_decode(&self.as_string(secret)?.to_string_lossy())?
                    }
                    _ => {
                        return Err(Fault::Throw(self.dom_exception(
                            "NotSupportedError".into(),
                            "unsupported key format".into(),
                        )?));
                    }
                };
                self.remember_crypto_key(
                    &algorithm.name,
                    algorithm.hash,
                    bytes,
                    extractable,
                    usages,
                )
            }
            Method::ExportKey => {
                let key = self.crypto_key(&argument(1)).ok_or_else(|| {
                    Error::new(ErrorKind::Type, "exportKey requires a CryptoKey")
                })?;
                let key = key.clone();
                if !key.extractable {
                    return Err(Fault::Throw(self.dom_exception(
                        "InvalidAccessError".into(),
                        "key is not extractable".into(),
                    )?));
                }
                let format = self.as_string(argument(0))?.to_string_lossy();
                match format.as_str() {
                    "raw" => self.array_buffer(key.bytes).map(Value::Object),
                    "jwk" => {
                        let jwk = self.object(ObjectKind::Ordinary)?;
                        self.set_property(jwk, "kty".into(), Value::String("oct".into()))?;
                        self.set_property(
                            jwk,
                            "k".into(),
                            Value::String(base64_url_encode(&key.bytes).as_str().into()),
                        )?;
                        self.set_property(
                            jwk,
                            "alg".into(),
                            Value::String(key.algorithm.as_str().into()),
                        )?;
                        self.set_property(
                            jwk,
                            "ext".into(),
                            Value::Boolean(key.extractable),
                        )?;
                        Ok(Value::Object(jwk))
                    }
                    _ => Err(Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "unsupported key format".into(),
                    )?)),
                }
            }
            Method::GenerateKey => {
                let algorithm = self.subtle_algorithm(&argument(0))?;
                let extractable = argument(1).truthy();
                let mut usages = Vec::new();
                if let Value::Object(usages_object) = argument(2) {
                    let length = self.array_like_length(usages_object)?;
                    for index in 0..length {
                        let item = self
                            .read_property(&argument(2), &index.to_string().as_str().into())?;
                        usages.push(self.as_string(item)?.to_string_lossy());
                    }
                }
                let bits = match algorithm.name.as_str() {
                    "AES-GCM" | "AES-CBC" | "AES-CTR" | "AES-KW" => {
                        algorithm.length.unwrap_or(128.0) as usize
                    }
                    "HMAC" => algorithm
                        .length
                        .unwrap_or(match algorithm.hash.as_deref() {
                            Some("SHA-1") => 160.0,
                            Some("SHA-384") => 384.0,
                            Some("SHA-512") => 512.0,
                            _ => 256.0,
                        }) as usize,
                    _ => {
                        return Err(Fault::Throw(self.dom_exception(
                            "NotSupportedError".into(),
                            "unsupported key algorithm".into(),
                        )?));
                    }
                };
                if bits == 0 || bits > 16_384 || bits % 8 != 0 {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "invalid key length".into(),
                    )?));
                }
                let mut bytes = vec![0u8; bits / 8];
                if getrandom::getrandom(&mut bytes).is_err() {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "random number generation failed".into(),
                    )?));
                }
                self.remember_crypto_key(
                    &algorithm.name,
                    algorithm.hash,
                    bytes,
                    extractable,
                    usages,
                )
            }
            Method::Encrypt | Method::Decrypt => {
                let algorithm = self.subtle_algorithm(&argument(0))?;
                let key = self.crypto_key(&argument(1)).cloned().ok_or_else(|| {
                    Error::new(ErrorKind::Type, "encrypt requires a CryptoKey")
                })?;
                let Value::Object(data) = argument(2) else {
                    return Err(Error::new(ErrorKind::Type, "encrypt requires a BufferSource").into());
                };
                let data = self
                    .buffer_source(data)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "encrypt requires a BufferSource"))?
                    .to_vec();
                if !key.algorithm.eq_ignore_ascii_case("AES-GCM") {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "only AES-GCM is supported".into(),
                    )?));
                }
                let Some(iv) = algorithm.iv else {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "AES-GCM requires an iv".into(),
                    )?));
                };
                if let Some(tag_length) = algorithm.tag_length
                    && tag_length != 128
                {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "only 128-bit authentication tags are supported".into(),
                    )?));
                }
                let suite = match key.bytes.len() {
                    16 => &ring::aead::AES_128_GCM,
                    32 => &ring::aead::AES_256_GCM,
                    _ => {
                        return Err(Fault::Throw(self.dom_exception(
                            "OperationError".into(),
                            "invalid AES key length".into(),
                        )?));
                    }
                };
                let unbound = match ring::aead::UnboundKey::new(suite, &key.bytes) {
                    Ok(key) => key,
                    Err(_) => {
                        return Err(Fault::Throw(self.dom_exception(
                            "OperationError".into(),
                            "invalid AES key".into(),
                        )?));
                    }
                };
                let sealing = ring::aead::LessSafeKey::new(unbound);
                let nonce = match ring::aead::Nonce::try_assume_unique_for_key(&iv) {
                    Ok(nonce) => nonce,
                    Err(_) => {
                        return Err(Fault::Throw(self.dom_exception(
                            "OperationError".into(),
                            "invalid iv".into(),
                        )?));
                    }
                };
                let additional = algorithm.additional_data.clone().unwrap_or_default();
                let mut output = data;
                let result = if matches!(method, Method::Encrypt) {
                    sealing
                        .seal_in_place_append_tag(
                            nonce,
                            ring::aead::Aad::from(additional.as_slice()),
                            &mut output,
                        )
                        .map(|()| output)
                } else {
                    sealing
                        .open_in_place(
                            nonce,
                            ring::aead::Aad::from(additional.as_slice()),
                            &mut output,
                        )
                        .map(|plain| plain.to_vec())
                };
                match result {
                    Ok(bytes) => self.array_buffer(bytes).map(Value::Object),
                    Err(_) => Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "AES-GCM operation failed".into(),
                    )?)),
                }
            }
            Method::Sign | Method::Verify => {
                let algorithm = self.subtle_algorithm(&argument(0))?;
                let key = self.crypto_key(&argument(1)).cloned().ok_or_else(|| {
                    Error::new(ErrorKind::Type, "sign requires a CryptoKey")
                })?;
                let data_index = if matches!(method, Method::Sign) { 2 } else { 3 };
                let Value::Object(data) = argument(data_index) else {
                    return Err(Error::new(ErrorKind::Type, "sign requires a BufferSource").into());
                };
                let data = self
                    .buffer_source(data)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "sign requires a BufferSource"))?
                    .to_vec();
                if !key.algorithm.eq_ignore_ascii_case("HMAC") {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "only HMAC signatures are supported".into(),
                    )?));
                }
                let hash = algorithm.hash.or(key.hash.clone()).unwrap_or_else(|| "SHA-256".into());
                let suite = match hash.as_str() {
                    "SHA-1" => ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
                    "SHA-384" => ring::hmac::HMAC_SHA384,
                    "SHA-512" => ring::hmac::HMAC_SHA512,
                    _ => ring::hmac::HMAC_SHA256,
                };
                let mac = ring::hmac::Key::new(suite, &key.bytes);
                if matches!(method, Method::Sign) {
                    let tag = ring::hmac::sign(&mac, &data);
                    return self.array_buffer(tag.as_ref().to_vec()).map(Value::Object);
                }
                let Value::Object(signature) = argument(2) else {
                    return Err(
                        Error::new(ErrorKind::Type, "verify requires a signature").into(),
                    );
                };
                let signature = self
                    .buffer_source(signature)
                    .ok_or_else(|| {
                        Error::new(ErrorKind::Type, "verify requires a signature")
                    })?
                    .to_vec();
                Ok(Value::Boolean(
                    ring::hmac::verify(&mac, &data, &signature).is_ok(),
                ))
            }
            Method::DeriveBits | Method::DeriveKey => {
                let algorithm = self.subtle_algorithm(&argument(0))?;
                let base = self.crypto_key(&argument(1)).cloned().ok_or_else(|| {
                    Error::new(ErrorKind::Type, "deriveBits requires a CryptoKey")
                })?;
                if !base.algorithm.eq_ignore_ascii_case("PBKDF2") {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "only PBKDF2 derivation is supported".into(),
                    )?));
                }
                let Some(salt) = algorithm.salt else {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "PBKDF2 requires a salt".into(),
                    )?));
                };
                let iterations = algorithm.iterations.unwrap_or(100_000);
                if iterations == 0 {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "PBKDF2 requires at least one iteration".into(),
                    )?));
                }
                let hash = algorithm.hash.or(base.hash.clone()).unwrap_or_else(|| "SHA-256".into());
                let suite = match hash.as_str() {
                    "SHA-1" => ring::pbkdf2::PBKDF2_HMAC_SHA1,
                    "SHA-384" => ring::pbkdf2::PBKDF2_HMAC_SHA384,
                    "SHA-512" => ring::pbkdf2::PBKDF2_HMAC_SHA512,
                    _ => ring::pbkdf2::PBKDF2_HMAC_SHA256,
                };
                // `deriveKey` asks for a key of the target algorithm's length.
                let mut target = None;
                let bits = if matches!(method, Method::DeriveKey) {
                    target = Some(self.subtle_algorithm(&argument(2))?);
                    let target_algorithm = target.as_ref().unwrap();
                    match target_algorithm.name.as_str() {
                        "AES-GCM" | "AES-CBC" | "AES-CTR" | "AES-KW" => {
                            target_algorithm.length.unwrap_or(128.0) as u32
                        }
                        "HMAC" => target_algorithm.length.unwrap_or(256.0) as u32,
                        _ => {
                            return Err(Fault::Throw(self.dom_exception(
                                "NotSupportedError".into(),
                                "unsupported derived key algorithm".into(),
                            )?));
                        }
                    }
                } else {
                    let length = self.as_number(argument(2))?;
                    if length <= 0.0 || length.fract() != 0.0 || length > 32_768.0 {
                        return Err(Fault::Throw(self.dom_exception(
                            "OperationError".into(),
                            "invalid derived bit length".into(),
                        )?));
                    }
                    length as u32
                };
                self.charge(1 + usize::try_from(iterations).unwrap_or(1))?;
                let mut output = vec![0u8; bits.div_ceil(8) as usize];
                // `iterations` is at least one, so the NonZero conversion always succeeds.
                let rounds = std::num::NonZeroU32::new(iterations).unwrap_or(std::num::NonZeroU32::MIN);
                ring::pbkdf2::derive(suite, rounds, &salt, &base.bytes, &mut output);
                if matches!(method, Method::DeriveKey) {
                    let target = target.unwrap();
                    let extractable = argument(3).truthy();
                    let mut usages = Vec::new();
                    if let Value::Object(usages_object) = argument(4) {
                        let length = self.array_like_length(usages_object)?;
                        for index in 0..length {
                            let item = self.read_property(
                                &argument(4),
                                &index.to_string().as_str().into(),
                            )?;
                            usages.push(self.as_string(item)?.to_string_lossy());
                        }
                    }
                    return self.remember_crypto_key(
                        &target.name,
                        target.hash,
                        output,
                        extractable,
                        usages,
                    );
                }
                self.array_buffer(output).map(Value::Object)
            }
            _ => Err(Error::new(ErrorKind::Type, "unsupported crypto operation").into()),
        }
    }
}

#[derive(Default, Clone)]
struct SubtleAlgorithm {
    name: String,
    hash: Option<String>,
    length: Option<f64>,
    iterations: Option<u32>,
    tag_length: Option<u32>,
    iv: Option<Vec<u8>>,
    salt: Option<Vec<u8>>,
    additional_data: Option<Vec<u8>>,
}

fn base64_url_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn base64_url_decode(text: &str) -> RuntimeResult<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text.trim_end_matches('='))
        .map_err(|_| Error::new(ErrorKind::Type, "invalid base64 in JWK").into())
}

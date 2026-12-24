mod asymmetric;
mod jwk;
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
    private: Option<bool>,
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
                let view = self.require_view(view)?;
                self.require_mutable_buffer(view.buffer)?;
                self.require_attached_buffer(view.buffer)?;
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
    fn crypto_failure<T>(&mut self, name: &str, message: &str) -> RuntimeResult<T> {
        Err(Fault::Throw(
            self.dom_exception(name.into(), message.into())?,
        ))
    }

    /// Normalize only the dictionary members for this operation. In particular,
    /// signing with HMAC must never read an operation-supplied `hash`: the hash
    /// belongs to the key's internal algorithm, not a mutable JS property.
    fn subtle_algorithm(
        &mut self,
        value: &Value,
        operation: Method,
    ) -> RuntimeResult<SubtleAlgorithm> {
        let name = if matches!(value, Value::Object(_)) {
            let name = self.read_property(value, &"name".into())?;
            if name == Value::Undefined {
                return Err(Error::new(ErrorKind::Type, "algorithm.name is required").into());
            }
            name
        } else {
            value.clone()
        };
        let name = self.as_string(name)?.to_string_lossy().to_ascii_uppercase();
        if matches!(
            name.as_str(),
            "ECDH" | "ECDSA" | "RSA-OAEP" | "RSA-PSS" | "RSASSA-PKCS1-V1_5"
        ) {
            let supported = match operation {
                Method::ImportKey | Method::GenerateKey => true,
                Method::Encrypt | Method::Decrypt => name == "RSA-OAEP",
                Method::Sign | Method::Verify => {
                    matches!(name.as_str(), "RSA-PSS" | "RSASSA-PKCS1-V1_5" | "ECDSA")
                }
                Method::DeriveBits | Method::DeriveKey => name == "ECDH",
                _ => false,
            };
            if !supported {
                return self.crypto_failure("NotSupportedError", "Invalid asymmetric operation");
            }
            let name = if name == "RSASSA-PKCS1-V1_5" {
                "RSASSA-PKCS1-v1_5".to_owned()
            } else {
                name
            };
            return Ok(SubtleAlgorithm {
                name,
                ..Default::default()
            });
        }
        let supported = match operation {
            Method::ImportKey => matches!(
                name.as_str(),
                "AES-GCM" | "AES-CBC" | "AES-CTR" | "AES-KW" | "HMAC" | "PBKDF2"
            ),
            Method::GenerateKey => matches!(
                name.as_str(),
                "AES-GCM" | "AES-CBC" | "AES-CTR" | "AES-KW" | "HMAC"
            ),
            Method::Encrypt | Method::Decrypt => name == "AES-GCM",
            Method::Sign | Method::Verify => name == "HMAC",
            Method::DeriveBits | Method::DeriveKey => name == "PBKDF2",
            _ => false,
        };
        if !supported {
            return self.crypto_failure(
                "NotSupportedError",
                "algorithm does not support this operation",
            );
        }
        let mut algorithm = SubtleAlgorithm {
            name,
            ..SubtleAlgorithm::default()
        };
        let member = |realm: &mut Self, name: &str| {
            if matches!(value, Value::Object(_)) {
                realm.read_property(value, &name.into())
            } else {
                Ok(Value::Undefined)
            }
        };
        let has_hash = algorithm.name == "HMAC"
            && matches!(operation, Method::ImportKey | Method::GenerateKey)
            || matches!(operation, Method::DeriveBits | Method::DeriveKey);
        if has_hash {
            let hash = member(self, "hash")?;
            if hash == Value::Undefined {
                return Err(Error::new(ErrorKind::Type, "algorithm.hash is required").into());
            }
            let hash = if matches!(hash, Value::Object(_)) {
                self.read_property(&hash, &"name".into())?
            } else {
                hash
            };
            let hash = self.as_string(hash)?.to_string_lossy().to_ascii_uppercase();
            if !matches!(hash.as_str(), "SHA-1" | "SHA-256" | "SHA-384" | "SHA-512") {
                return self.crypto_failure("NotSupportedError", "unsupported hash algorithm");
            }
            algorithm.hash = Some(hash);
        }
        if matches!(operation, Method::GenerateKey)
            || algorithm.name == "HMAC" && matches!(operation, Method::ImportKey)
        {
            let length = member(self, "length")?;
            if length != Value::Undefined {
                algorithm.length = Some(self.crypto_unsigned(length, u32::MAX)? as f64);
            } else if algorithm.name.starts_with("AES-") {
                return Err(Error::new(ErrorKind::Type, "algorithm.length is required").into());
            }
        }
        if matches!(operation, Method::Encrypt | Method::Decrypt) {
            algorithm.iv = Some(self.crypto_buffer_member(value, "iv", true)?.unwrap());
            algorithm.additional_data =
                self.crypto_buffer_member(value, "additionalData", false)?;
            let tag = member(self, "tagLength")?;
            if tag != Value::Undefined {
                algorithm.tag_length = Some(self.crypto_unsigned(tag, 255)?);
            }
        }
        if matches!(operation, Method::DeriveBits | Method::DeriveKey) {
            algorithm.salt = Some(self.crypto_buffer_member(value, "salt", true)?.unwrap());
            let iterations = member(self, "iterations")?;
            if iterations == Value::Undefined {
                return Err(Error::new(ErrorKind::Type, "algorithm.iterations is required").into());
            }
            algorithm.iterations = Some(self.crypto_unsigned(iterations, u32::MAX)?);
        }
        Ok(algorithm)
    }

    fn crypto_unsigned(&mut self, value: Value, maximum: u32) -> RuntimeResult<u32> {
        let number = self.as_number(value)?.trunc();
        if !number.is_finite() || number < 0.0 || number > f64::from(maximum) {
            return Err(
                Error::new(ErrorKind::Type, "algorithm integer is outside its range").into(),
            );
        }
        Ok(number as u32)
    }

    fn crypto_buffer_member(
        &mut self,
        algorithm: &Value,
        name: &str,
        required: bool,
    ) -> RuntimeResult<Option<Vec<u8>>> {
        let value = if matches!(algorithm, Value::Object(_)) {
            self.read_property(algorithm, &name.into())?
        } else {
            Value::Undefined
        };
        if !required && value == Value::Undefined {
            return Ok(None);
        }
        let Value::Object(id) = value else {
            return Err(
                Error::new(ErrorKind::Type, "algorithm requires a BufferSource member").into(),
            );
        };
        self.buffer_source(id)
            .map(|bytes| Some(bytes.to_vec()))
            .ok_or_else(|| {
                Error::new(ErrorKind::Type, "algorithm requires a BufferSource member").into()
            })
    }

    fn crypto_usages(&mut self, value: Value) -> RuntimeResult<Vec<String>> {
        if !matches!(value, Value::Object(_)) {
            return Err(
                Error::new(ErrorKind::Type, "key usages must be an iterable object").into(),
            );
        }
        let mut iterator = self.iterate(value)?;
        let mut usages = Vec::new();
        while let Some(value) = iterator.next(self)? {
            let result = (|| {
                let usage = self.as_string(value)?.to_string_lossy();
                if !matches!(
                    usage.as_str(),
                    "encrypt"
                        | "decrypt"
                        | "sign"
                        | "verify"
                        | "deriveKey"
                        | "deriveBits"
                        | "wrapKey"
                        | "unwrapKey"
                ) {
                    return Err(Error::new(ErrorKind::Type, "invalid KeyUsage value").into());
                }
                // Key usages are normalized to an ordered set.
                if !usages.contains(&usage) {
                    usages.push(usage);
                }
                Ok(())
            })();
            if let Err(error) = result {
                let _ = iterator.close(self);
                return Err(error);
            }
        }
        Ok(usages)
    }

    fn validate_crypto_usages(&mut self, algorithm: &str, usages: &[String]) -> RuntimeResult<()> {
        let allowed: &[&str] = match algorithm {
            "AES-GCM" | "AES-CBC" | "AES-CTR" => &["encrypt", "decrypt", "wrapKey", "unwrapKey"],
            "AES-KW" => &["wrapKey", "unwrapKey"],
            "HMAC" => &["sign", "verify"],
            "PBKDF2" => &["deriveKey", "deriveBits"],
            _ => return self.crypto_failure("NotSupportedError", "unsupported key algorithm"),
        };
        if usages.is_empty()
            || usages
                .iter()
                .any(|usage| !allowed.contains(&usage.as_str()))
        {
            return self.crypto_failure(
                "SyntaxError",
                "key usages are empty or invalid for this algorithm",
            );
        }
        Ok(())
    }

    fn crypto_operation_key(
        &mut self,
        value: &Value,
        algorithm: &str,
        usage: &str,
    ) -> RuntimeResult<CryptoKey> {
        let key = self
            .crypto_key(value)
            .cloned()
            .ok_or_else(|| Error::new(ErrorKind::Type, "operation requires a CryptoKey"))?;
        if key.algorithm != algorithm || !key.usages.iter().any(|value| value == usage) {
            return self.crypto_failure(
                "InvalidAccessError",
                "key algorithm or usages do not permit this operation",
            );
        }
        Ok(key)
    }

    fn crypto_generated_length(&mut self, algorithm: &SubtleAlgorithm) -> RuntimeResult<usize> {
        let bits = if algorithm.name.starts_with("AES-") {
            let bits = algorithm.length.unwrap_or(0.0) as usize;
            if !matches!(bits, 128 | 192 | 256) {
                return self.crypto_failure("OperationError", "invalid AES key length");
            }
            bits
        } else {
            // HMAC defaults to its hash block size, not its output size.
            algorithm.length.unwrap_or(match algorithm.hash.as_deref() {
                Some("SHA-384" | "SHA-512") => 1024.0,
                _ => 512.0,
            }) as usize
        };
        if bits == 0 || bits > 16_384 || bits % 8 != 0 {
            return self.crypto_failure("OperationError", "unsupported key length");
        }
        Ok(bits)
    }

    fn validate_crypto_material(
        &mut self,
        algorithm: &SubtleAlgorithm,
        bytes: &[u8],
    ) -> RuntimeResult<()> {
        match algorithm.name.as_str() {
            "AES-GCM" | "AES-CBC" | "AES-CTR" | "AES-KW"
                if !matches!(bytes.len(), 16 | 24 | 32) =>
            {
                self.crypto_failure("DataError", "invalid AES key length")
            }
            "HMAC"
                if bytes.is_empty()
                    || algorithm
                        .length
                        .is_some_and(|length| length != (bytes.len() * 8) as f64) =>
            {
                self.crypto_failure("DataError", "invalid HMAC key length")
            }
            _ => Ok(()),
        }
    }

    fn validate_crypto_jwk(
        &mut self,
        jwk: &Value,
        algorithm: &SubtleAlgorithm,
        bytes: &[u8],
        extractable: bool,
        usages: &[String],
    ) -> RuntimeResult<()> {
        let kty = self.read_property(jwk, &"kty".into())?;
        if self.as_string(kty)?.to_string_lossy() != "oct" {
            return self.crypto_failure("DataError", "symmetric JWK requires kty oct");
        }
        let alg = self.read_property(jwk, &"alg".into())?;
        if alg != Value::Undefined
            && self.as_string(alg)?.to_string_lossy()
                != jwk_algorithm(&algorithm.name, algorithm.hash.as_deref(), bytes.len())
        {
            return self
                .crypto_failure("DataError", "JWK algorithm does not match the imported key");
        }
        let use_value = self.read_property(jwk, &"use".into())?;
        if use_value != Value::Undefined
            && self.as_string(use_value)?.to_string_lossy()
                != if algorithm.name == "HMAC" {
                    "sig"
                } else {
                    "enc"
                }
        {
            return self.crypto_failure("DataError", "JWK use does not match the imported key");
        }
        self.validate_jwk_permissions(jwk, extractable, usages)
    }

    fn validate_jwk_permissions(
        &mut self,
        jwk: &Value,
        extractable: bool,
        usages: &[String],
    ) -> RuntimeResult<()> {
        let operations = self.read_property(jwk, &"key_ops".into())?;
        if operations != Value::Undefined {
            if !matches!(operations, Value::Object(_)) {
                return Err(Error::new(ErrorKind::Type, "JWK key_ops must be a sequence").into());
            }
            let mut iterator = self.iterate(operations)?;
            let mut permitted = Vec::new();
            while let Some(value) = iterator.next(self)? {
                let value = self.as_string(value)?.to_string_lossy();
                if permitted.contains(&value) {
                    let _ = iterator.close(self);
                    return self.crypto_failure("DataError", "JWK key_ops contains duplicates");
                }
                permitted.push(value);
            }
            if usages.iter().any(|usage| !permitted.contains(usage)) {
                return self.crypto_failure("DataError", "JWK key_ops excludes a requested usage");
            }
        }
        let ext = self.read_property(jwk, &"ext".into())?;
        if ext != Value::Undefined && !ext.truthy() && extractable {
            return self.crypto_failure("DataError", "JWK forbids extraction");
        }
        Ok(())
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
        let length = bytes.len() * 8;
        let id = self.object(ObjectKind::CryptoKey(Box::new(CryptoKey {
            algorithm: algorithm.to_owned(),
            hash: hash.clone(),
            bytes,
            extractable,
            usages: usages.clone(),
            private: None,
        })))?;
        self.set_property(id, "type".into(), Value::String("secret".into()))?;
        self.set_property(id, "extractable".into(), Value::Boolean(extractable))?;
        let details = self.object(ObjectKind::Ordinary)?;
        self.set_property(details, "name".into(), Value::String(algorithm.into()))?;
        if algorithm != "PBKDF2" {
            self.set_property(details, "length".into(), Value::Number(length as f64))?;
        }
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
                let algorithm = self.subtle_algorithm(&argument(2), Method::ImportKey)?;
                if algorithm.name.starts_with("EC") || algorithm.name.starts_with("RSA") {
                    return self.key_pair_operation(method, &algorithm.name, &arguments);
                }
                let extractable = argument(3).truthy();
                let usages = self.crypto_usages(argument(4))?;
                self.validate_crypto_usages(&algorithm.name, &usages)?;
                if algorithm.name == "PBKDF2" {
                    if format != "raw" {
                        return self.crypto_failure(
                            "NotSupportedError",
                            "PBKDF2 only imports raw key material",
                        );
                    }
                    if extractable {
                        return self
                            .crypto_failure("SyntaxError", "PBKDF2 keys cannot be extractable");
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
                        match base64_url_decode(&self.as_string(secret)?.to_string_lossy()) {
                            Ok(bytes) => bytes,
                            Err(_) => {
                                return self.crypto_failure(
                                    "DataError",
                                    "invalid base64url JWK key material",
                                );
                            }
                        }
                    }
                    _ => {
                        return Err(Fault::Throw(self.dom_exception(
                            "NotSupportedError".into(),
                            "unsupported key format".into(),
                        )?));
                    }
                };
                self.validate_crypto_material(&algorithm, &bytes)?;
                if format == "jwk" {
                    self.validate_crypto_jwk(
                        &argument(1),
                        &algorithm,
                        &bytes,
                        extractable,
                        &usages,
                    )?;
                }
                self.remember_crypto_key(
                    &algorithm.name,
                    algorithm.hash,
                    bytes,
                    extractable,
                    usages,
                )
            }
            Method::ExportKey => {
                let key = self
                    .crypto_key(&argument(1))
                    .ok_or_else(|| Error::new(ErrorKind::Type, "exportKey requires a CryptoKey"))?;
                let key = key.clone();
                if !key.extractable {
                    return Err(Fault::Throw(self.dom_exception(
                        "InvalidAccessError".into(),
                        "key is not extractable".into(),
                    )?));
                }
                let format = self.as_string(argument(0))?.to_string_lossy();
                if key.private.is_some() {
                    return self.export_asymmetric(key, &format);
                }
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
                            Value::String(
                                jwk_algorithm(&key.algorithm, key.hash.as_deref(), key.bytes.len())
                                    .as_str()
                                    .into(),
                            ),
                        )?;
                        self.set_property(jwk, "ext".into(), Value::Boolean(key.extractable))?;
                        let operations = self.array_values(
                            key.usages
                                .into_iter()
                                .map(|usage| Value::String(usage.as_str().into())),
                        )?;
                        self.set_property(jwk, "key_ops".into(), operations)?;
                        Ok(Value::Object(jwk))
                    }
                    _ => Err(Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "unsupported key format".into(),
                    )?)),
                }
            }
            Method::GenerateKey => {
                let algorithm = self.subtle_algorithm(&argument(0), method)?;
                if algorithm.name.starts_with("EC") || algorithm.name.starts_with("RSA") {
                    return self.key_pair_operation(method, &algorithm.name, &arguments);
                }
                let extractable = argument(1).truthy();
                let usages = self.crypto_usages(argument(2))?;
                self.validate_crypto_usages(&algorithm.name, &usages)?;
                let bits = self.crypto_generated_length(&algorithm)?;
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
                let algorithm = self.subtle_algorithm(&argument(0), method)?;
                let usage = if matches!(method, Method::Encrypt) {
                    "encrypt"
                } else {
                    "decrypt"
                };
                let key = self.crypto_operation_key(&argument(1), &algorithm.name, usage)?;
                if key.private.is_some() {
                    return self.asymmetric_op(method, key, &arguments);
                }
                let Value::Object(data) = argument(2) else {
                    return Err(
                        Error::new(ErrorKind::Type, "encrypt requires a BufferSource").into(),
                    );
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
                        return Err(Fault::Throw(
                            self.dom_exception("OperationError".into(), "invalid iv".into())?,
                        ));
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
                let algorithm = self.subtle_algorithm(&argument(0), method)?;
                let usage = if matches!(method, Method::Sign) {
                    "sign"
                } else {
                    "verify"
                };
                let key = self.crypto_operation_key(&argument(1), &algorithm.name, usage)?;
                if key.private.is_some() {
                    return self.asymmetric_op(method, key, &arguments);
                }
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
                let hash = key.hash.as_deref().expect("validated HMAC key hash");
                let suite = match hash {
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
                    return Err(Error::new(ErrorKind::Type, "verify requires a signature").into());
                };
                let signature = self
                    .buffer_source(signature)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "verify requires a signature"))?
                    .to_vec();
                Ok(Value::Boolean(
                    ring::hmac::verify(&mac, &data, &signature).is_ok(),
                ))
            }
            Method::DeriveBits | Method::DeriveKey => {
                let algorithm = self.subtle_algorithm(&argument(0), method)?;
                let usage = if matches!(method, Method::DeriveKey) {
                    "deriveKey"
                } else {
                    "deriveBits"
                };
                let base = self.crypto_operation_key(&argument(1), &algorithm.name, usage)?;
                if base.private.is_some() {
                    return self.asymmetric_op(method, base, &arguments);
                }
                let Some(salt) = algorithm.salt else {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "PBKDF2 requires a salt".into(),
                    )?));
                };
                let iterations = algorithm.iterations.expect("normalized PBKDF2 iterations");
                if iterations == 0 {
                    return Err(Fault::Throw(self.dom_exception(
                        "OperationError".into(),
                        "PBKDF2 requires at least one iteration".into(),
                    )?));
                }
                let hash = algorithm.hash.clone().expect("normalized PBKDF2 hash");
                let suite = match hash.as_str() {
                    "SHA-1" => ring::pbkdf2::PBKDF2_HMAC_SHA1,
                    "SHA-384" => ring::pbkdf2::PBKDF2_HMAC_SHA384,
                    "SHA-512" => ring::pbkdf2::PBKDF2_HMAC_SHA512,
                    _ => ring::pbkdf2::PBKDF2_HMAC_SHA256,
                };
                // `deriveKey` asks for a key of the target algorithm's length.
                let mut target = None;
                let bits = if matches!(method, Method::DeriveKey) {
                    target = Some(self.subtle_algorithm(&argument(2), Method::GenerateKey)?);
                    let target_algorithm = target.as_ref().unwrap();
                    self.crypto_generated_length(target_algorithm)? as u32
                } else {
                    let length = self.as_number(argument(2))?;
                    if !length.is_finite()
                        || length < 0.0
                        || length.fract() != 0.0
                        || length % 8.0 != 0.0
                        || length > 32_768.0
                        || argument(2) == Value::Null
                    {
                        return Err(Fault::Throw(self.dom_exception(
                            "OperationError".into(),
                            "invalid derived bit length".into(),
                        )?));
                    }
                    length as u32
                };
                let usages = if let Some(target) = &target {
                    let usages = self.crypto_usages(argument(4))?;
                    self.validate_crypto_usages(&target.name, &usages)?;
                    usages
                } else {
                    Vec::new()
                };
                self.charge(1 + usize::try_from(iterations).unwrap_or(1))?;
                let mut output = vec![0u8; bits.div_ceil(8) as usize];
                // `iterations` is at least one, so the NonZero conversion always succeeds.
                let rounds =
                    std::num::NonZeroU32::new(iterations).unwrap_or(std::num::NonZeroU32::MIN);
                ring::pbkdf2::derive(suite, rounds, &salt, &base.bytes, &mut output);
                if matches!(method, Method::DeriveKey) {
                    let target = target.unwrap();
                    let extractable = argument(3).truthy();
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
        .decode(text)
        .map_err(|_| Error::new(ErrorKind::Type, "invalid base64 in JWK").into())
}

fn jwk_algorithm(algorithm: &str, hash: Option<&str>, bytes: usize) -> String {
    match algorithm {
        "HMAC" => match hash {
            Some("SHA-1") => "HS1",
            Some("SHA-384") => "HS384",
            Some("SHA-512") => "HS512",
            _ => "HS256",
        }
        .to_owned(),
        "AES-GCM" => format!("A{}GCM", bytes * 8),
        "AES-CBC" => format!("A{}CBC", bytes * 8),
        "AES-CTR" => format!("A{}CTR", bytes * 8),
        "AES-KW" => format!("A{}KW", bytes * 8),
        _ => algorithm.to_owned(),
    }
}

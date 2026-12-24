// Key material never crosses into JS properties. Exports and operations use
// the native key metadata even if a page replaces a key's visible properties.
use super::*;
use aws_lc_rs::{
    agreement as ec,
    encoding::{AsDer, Pkcs8V1Der, PublicKeyX509Der},
    rand::SystemRandom,
    rsa,
    signature::{self as sig, KeyPair},
};
use spki::der::Decode;

pub(super) fn operation(_: impl std::fmt::Debug) -> Error {
    Error::new(ErrorKind::Type, "Invalid key or cryptographic operation")
}
pub(super) fn curve(name: &str) -> Result<&'static ec::Algorithm, Error> {
    match name {
        "P-256" => Ok(&ec::ECDH_P256),
        "P-384" => Ok(&ec::ECDH_P384),
        "P-521" => Ok(&ec::ECDH_P521),
        _ => Err(operation(())),
    }
}
fn uses(name: &str, private: bool) -> &'static [&'static str] {
    match (name, private) {
        ("ECDH", true) => &["deriveKey", "deriveBits"],
        ("ECDH", false) => &[],
        ("RSA-OAEP", true) => &["decrypt", "unwrapKey"],
        ("RSA-OAEP", false) => &["encrypt", "wrapKey"],
        (_, true) => &["sign"],
        (_, false) => &["verify"],
    }
}

pub(super) fn raw_point(spki: &[u8]) -> Result<Vec<u8>, Error> {
    let info = spki::SubjectPublicKeyInfoRef::from_der(spki).map_err(operation)?;
    Ok(info
        .subject_public_key
        .as_bytes()
        .ok_or_else(|| operation(()))?
        .to_vec())
}

fn generate(param: &str, bits: u32) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let (private, public): (Pkcs8V1Der<'_>, PublicKeyX509Der<'_>) = if bits == 0 {
        let key = ec::PrivateKey::generate(curve(param)?).map_err(operation)?;
        (
            key.as_der().map_err(operation)?,
            key.compute_public_key()
                .map_err(operation)?
                .as_der()
                .map_err(operation)?,
        )
    } else {
        let size = match bits {
            2048 => rsa::KeySize::Rsa2048,
            3072 => rsa::KeySize::Rsa3072,
            4096 => rsa::KeySize::Rsa4096,
            _ => return Err(operation(())),
        };
        let key = rsa::PrivateDecryptingKey::generate(size).map_err(operation)?;
        (
            key.as_der().map_err(operation)?,
            key.public_key().as_der().map_err(operation)?,
        )
    };
    Ok((private.as_ref().to_vec(), public.as_ref().to_vec()))
}

impl Realm {
    fn key_hash(&mut self, options: &Value) -> RuntimeResult<String> {
        let mut hash = self.read_property(options, &"hash".into())?;
        if matches!(hash, Value::Object(_)) {
            hash = self.read_property(&hash, &"name".into())?;
        }
        let hash = self.as_string(hash)?.to_string_lossy().to_ascii_uppercase();
        if !matches!(hash.as_str(), "SHA-256" | "SHA-384" | "SHA-512") {
            return self.crypto_failure("NotSupportedError", "Unsupported hash");
        }
        Ok(hash)
    }
    fn key_input(&self, value: Value) -> RuntimeResult<Vec<u8>> {
        let Value::Object(id) = value else {
            return Err(operation(()).into());
        };
        Ok(self
            .buffer_source(id)
            .ok_or_else(|| operation(()))?
            .to_vec())
    }
    fn asymmetric_key(
        &mut self,
        name: &str,
        param: &str,
        bytes: Vec<u8>,
        private: bool,
        extractable: bool,
        usages: Vec<String>,
    ) -> RuntimeResult<Value> {
        if (private && usages.is_empty())
            || usages
                .iter()
                .any(|u| !uses(name, private).contains(&u.as_str()))
        {
            return self.crypto_failure("SyntaxError", "Invalid key usages");
        }
        let ec_key = name.starts_with("EC");
        let details = self.object(ObjectKind::Ordinary)?;
        self.set_property(details, "name".into(), Value::String(name.into()))?;
        if ec_key {
            let algorithm = curve(param)?;
            if private {
                ec::PrivateKey::from_private_key_der(algorithm, &bytes).map_err(operation)?;
            } else {
                ec::ParsedPublicKey::try_from(ec::UnparsedPublicKey::new(algorithm, &bytes))
                    .map_err(operation)?;
            }
            self.set_property(details, "namedCurve".into(), Value::String(param.into()))?;
        } else {
            let public = if private {
                rsa::KeyPair::from_pkcs8(&bytes)
                    .map_err(operation)?
                    .public_key()
                    .clone()
            } else {
                rsa::PublicKey::from_der(&bytes).map_err(operation)?
            };
            let exponent =
                self.byte_array(public.exponent().big_endian_without_leading_zero().to_vec())?;
            self.set_property(details, "publicExponent".into(), exponent)?;
            self.set_property(
                details,
                "modulusLength".into(),
                Value::Number((public.modulus_len() * 8) as f64),
            )?;
            let hash = self.object(ObjectKind::Ordinary)?;
            self.set_property(hash, "name".into(), Value::String(param.into()))?;
            self.set_property(details, "hash".into(), Value::Object(hash))?;
        }
        let key = self.object(ObjectKind::CryptoKey(Box::new(CryptoKey {
            algorithm: name.to_owned(),
            hash: Some(param.to_owned()),
            bytes,
            private: Some(private),
            extractable,
            usages: usages.clone(),
        })))?;
        let list = self.array_values(usages.iter().map(|u| Value::String(u.as_str().into())))?;
        for (field, value) in [
            (
                "type",
                Value::String(if private { "private" } else { "public" }.into()),
            ),
            ("algorithm", Value::Object(details)),
            ("extractable", Value::Boolean(extractable)),
            ("usages", list),
        ] {
            self.create_data_property(key, field.into(), value)?;
        }
        Ok(Value::Object(key))
    }

    pub(super) fn key_pair_operation(
        &mut self,
        method: Method,
        name: &str,
        args: &[Value],
    ) -> RuntimeResult<Value> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Undefined);
        let import = matches!(method, Method::ImportKey);
        let index = if import { 2 } else { 0 };
        let options = arg(index);
        let extractable = arg(index + 1).truthy();
        let usages = self.crypto_usages(arg(index + 2))?;
        let is_ec = name.starts_with("EC");
        let param = if is_ec {
            let v = self.read_property(&options, &"namedCurve".into())?;
            self.as_string(v)?.to_string_lossy()
        } else {
            self.key_hash(&options)?
        };
        if import {
            let format = self.as_string(arg(0))?.to_string_lossy();
            let (format, mut bytes) = if format == "jwk" {
                self.import_pair_jwk(&arg(1), name, &param, extractable, &usages)?
            } else {
                (format.as_str(), self.key_input(arg(1))?)
            };
            let private = match format {
                "pkcs8" => true,
                "spki" => false,
                "raw" if is_ec && bytes.first() == Some(&4) => {
                    use spki::der::{Encode, asn1::BitStringRef};
                    use spki::{AlgorithmIdentifier, ObjectIdentifier, SubjectPublicKeyInfo};
                    let oid = match param.as_str() {
                        "P-256" => ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7"),
                        "P-384" => ObjectIdentifier::new_unwrap("1.3.132.0.34"),
                        "P-521" => ObjectIdentifier::new_unwrap("1.3.132.0.35"),
                        _ => {
                            return self
                                .crypto_failure("NotSupportedError", "Unsupported EC curve");
                        }
                    };
                    bytes = SubjectPublicKeyInfo {
                        algorithm: AlgorithmIdentifier {
                            oid: ObjectIdentifier::new_unwrap("1.2.840.10045.2.1"),
                            parameters: Some(oid),
                        },
                        subject_public_key: BitStringRef::from_bytes(&bytes).map_err(operation)?,
                    }
                    .to_der()
                    .map_err(operation)?;
                    false
                }
                _ => return self.crypto_failure("NotSupportedError", "Unsupported key format"),
            };
            return self.asymmetric_key(name, &param, bytes, private, extractable, usages);
        }
        let bits = if is_ec {
            0
        } else {
            let v = self.read_property(&options, &"modulusLength".into())?;
            let bits = self.crypto_unsigned(v, 4096)?;
            let e = self
                .crypto_buffer_member(&options, "publicExponent", true)?
                .unwrap();
            if e != [1, 0, 1] || !matches!(bits, 2048 | 3072 | 4096) {
                return self.crypto_failure("OperationError", "Unsupported RSA parameters");
            }
            self.charge(100_000)?;
            bits
        };
        let (priv_uses, pub_uses): (Vec<_>, Vec<_>) = usages
            .into_iter()
            .partition(|u| uses(name, true).contains(&u.as_str()));
        if priv_uses.is_empty()
            || pub_uses
                .iter()
                .any(|u| !uses(name, false).contains(&u.as_str()))
        {
            return self.crypto_failure("SyntaxError", "Invalid key pair usages");
        }
        let (private, public) = generate(&param, bits)?;
        let private = self.asymmetric_key(name, &param, private, true, extractable, priv_uses)?;
        let public = self.asymmetric_key(name, &param, public, false, true, pub_uses)?;
        let pair = self.object(ObjectKind::Ordinary)?;
        self.create_data_property(pair, "privateKey".into(), private)?;
        self.create_data_property(pair, "publicKey".into(), public)?;
        Ok(Value::Object(pair))
    }

    pub(super) fn export_asymmetric(
        &mut self,
        key: CryptoKey,
        format: &str,
    ) -> RuntimeResult<Value> {
        if format == "jwk" {
            return self.export_pair_jwk(key);
        }
        let bytes = match (format, key.private) {
            ("pkcs8", Some(true)) | ("spki", Some(false)) => key.bytes,
            ("raw", Some(false)) if key.algorithm.starts_with("EC") => raw_point(&key.bytes)?,
            _ => return self.crypto_failure("InvalidAccessError", "Invalid asymmetric key format"),
        };
        self.array_buffer(bytes).map(Value::Object)
    }

    pub(super) fn asymmetric_op(
        &mut self,
        method: Method,
        key: CryptoKey,
        args: &[Value],
    ) -> RuntimeResult<Value> {
        use sig::VerificationAlgorithm;
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Undefined);
        let options = arg(0);
        let param = key.hash.as_deref().ok_or_else(|| operation(()))?;
        if key.algorithm == "ECDH" {
            let peer = self.read_property(&options, &"public".into())?;
            let Some(peer) = self.crypto_key(&peer).filter(|k| {
                k.private == Some(false) && k.algorithm == "ECDH" && k.hash == key.hash
            }) else {
                return self.crypto_failure("InvalidAccessError", "Incompatible ECDH key");
            };
            let alg = curve(param)?;
            let private =
                ec::PrivateKey::from_private_key_der(alg, &key.bytes).map_err(operation)?;
            let public = ec::UnparsedPublicKey::new(alg, &peer.bytes);
            let mut secret = ec::agree(&private, public, operation(()), |s| Ok(s.to_vec()))?;
            let target = if matches!(method, Method::DeriveKey) {
                Some(self.subtle_algorithm(&arg(2), Method::GenerateKey)?)
            } else {
                None
            };
            let bits = if let Some(target) = &target {
                self.crypto_generated_length(target)?
            } else if arg(2).nullish() {
                secret.len() * 8
            } else {
                self.crypto_unsigned(arg(2), u32::MAX)? as usize
            };
            if bits > secret.len() * 8 {
                return self.crypto_failure("OperationError", "ECDH length exceeds secret");
            }
            secret.truncate(bits.div_ceil(8));
            if bits % 8 != 0 {
                *secret.last_mut().unwrap() &= 0xff << (8 - bits % 8);
            }
            if let Some(target) = target {
                let usages = self.crypto_usages(arg(4))?;
                self.validate_crypto_usages(&target.name, &usages)?;
                return self.remember_crypto_key(
                    &target.name,
                    target.hash,
                    secret,
                    arg(3).truthy(),
                    usages,
                );
            }
            return self.array_buffer(secret).map(Value::Object);
        }
        let verify = matches!(method, Method::Verify);
        let data = self.key_input(arg(if verify { 3 } else { 2 }))?;
        let rng = SystemRandom::new();
        let bytes = match key.algorithm.as_str() {
            "RSA-OAEP" => {
                let label = self.crypto_buffer_member(&options, "label", false)?;
                let alg = match param {
                    "SHA-256" => &rsa::OAEP_SHA256_MGF1SHA256,
                    "SHA-384" => &rsa::OAEP_SHA384_MGF1SHA384,
                    "SHA-512" => &rsa::OAEP_SHA512_MGF1SHA512,
                    _ => return Err(operation(()).into()),
                };
                let mut out = vec![0; 1024];
                let result = if matches!(method, Method::Encrypt) {
                    let public =
                        rsa::PublicEncryptingKey::from_der(&key.bytes).map_err(operation)?;
                    rsa::OaepPublicEncryptingKey::new(public)
                        .map_err(operation)?
                        .encrypt(alg, &data, &mut out, label.as_deref())
                } else {
                    let private =
                        rsa::PrivateDecryptingKey::from_pkcs8(&key.bytes).map_err(operation)?;
                    rsa::OaepPrivateDecryptingKey::new(private)
                        .map_err(operation)?
                        .decrypt(alg, &data, &mut out, label.as_deref())
                };
                let Ok(bytes) = result else {
                    return self.crypto_failure("OperationError", "RSA-OAEP operation failed");
                };
                bytes.to_vec()
            }
            "ECDSA" => {
                let hash = self.key_hash(&options)?;
                let (sign, check) = match (param, hash.as_str()) {
                    ("P-256", "SHA-256") => (
                        &sig::ECDSA_P256_SHA256_FIXED_SIGNING,
                        &sig::ECDSA_P256_SHA256_FIXED,
                    ),
                    ("P-384", "SHA-384") => (
                        &sig::ECDSA_P384_SHA384_FIXED_SIGNING,
                        &sig::ECDSA_P384_SHA384_FIXED,
                    ),
                    ("P-521", "SHA-512") => (
                        &sig::ECDSA_P521_SHA512_FIXED_SIGNING,
                        &sig::ECDSA_P521_SHA512_FIXED,
                    ),
                    _ => {
                        return self.crypto_failure(
                            "NotSupportedError",
                            "Unsupported curve and hash combination",
                        );
                    }
                };
                if verify {
                    return Ok(Value::Boolean(
                        check
                            .verify_sig(&raw_point(&key.bytes)?, &data, &self.key_input(arg(2))?)
                            .is_ok(),
                    ));
                }
                let private = sig::EcdsaKeyPair::from_pkcs8(sign, &key.bytes).map_err(operation)?;
                private
                    .sign(&rng, &data)
                    .map_err(operation)?
                    .as_ref()
                    .to_vec()
            }
            _ => {
                let pss = key.algorithm == "RSA-PSS";
                let (mut sign, mut check) = match (pss, param) {
                    (true, "SHA-256") => (sig::RSA_PSS_SHA256, sig::RSA_PSS_2048_8192_SHA256),
                    (true, "SHA-384") => (sig::RSA_PSS_SHA384, sig::RSA_PSS_2048_8192_SHA384),
                    (true, "SHA-512") => (sig::RSA_PSS_SHA512, sig::RSA_PSS_2048_8192_SHA512),
                    (false, "SHA-256") => (sig::RSA_PKCS1_SHA256, sig::RSA_PKCS1_2048_8192_SHA256),
                    (false, "SHA-384") => (sig::RSA_PKCS1_SHA384, sig::RSA_PKCS1_2048_8192_SHA384),
                    (false, "SHA-512") => (sig::RSA_PKCS1_SHA512, sig::RSA_PKCS1_2048_8192_SHA512),
                    _ => return Err(operation(()).into()),
                };
                if pss {
                    let salt = self.read_property(&options, &"saltLength".into())?;
                    let salt =
                        rsa::RsaPssSaltLength::Custom(self.crypto_unsigned(salt, 1024)? as u16);
                    sign = sign.with_pss_salt_length(salt);
                    check = check.with_pss_salt_length(salt);
                }
                if verify {
                    let public = rsa::PublicKey::from_der(&key.bytes).map_err(operation)?;
                    return Ok(Value::Boolean(
                        check
                            .verify_sig(public.as_ref(), &data, &self.key_input(arg(2))?)
                            .is_ok(),
                    ));
                }
                let private = rsa::KeyPair::from_pkcs8(&key.bytes).map_err(operation)?;
                let mut out = vec![0; private.public_modulus_len()];
                private
                    .sign(&sign, &rng, &data, &mut out)
                    .map_err(operation)?;
                out
            }
        };
        self.array_buffer(bytes).map(Value::Object)
    }
}

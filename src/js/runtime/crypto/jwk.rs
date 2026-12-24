use super::asymmetric::{curve, operation, raw_point};
use super::*;
use aws_lc_rs::{
    agreement as ec,
    encoding::{AsBigEndian, AsDer, EcPrivateKeyBin, Pkcs8V1Der, PublicKeyX509Der},
    rsa,
};
use spki::der::{
    Decode, Reader, SliceReader,
    asn1::{AnyRef, OctetStringRef, UintRef},
};

fn jose(name: &str, param: &str) -> Option<String> {
    let size = param.split_once('-')?.1;
    Some(match name {
        "RSA-OAEP" => format!("RSA-OAEP-{size}"),
        "RSA-PSS" => format!("PS{size}"),
        "RSASSA-PKCS1-v1_5" => format!("RS{size}"),
        "ECDSA" => format!("ES{}", if size == "521" { "512" } else { size }),
        _ => return None,
    })
}

// Only decode the library's canonical two-prime PKCS#8 serialization.
fn private_components(bytes: &[u8]) -> spki::der::Result<Vec<Vec<u8>>> {
    SliceReader::new(bytes)?.sequence(|r| {
        u8::decode(r)?;
        AnyRef::decode(r)?;
        let body = OctetStringRef::decode(r)?;
        SliceReader::new(body.as_bytes())?.sequence(|r| {
            u8::decode(r)?;
            (0..8)
                .map(|_| UintRef::decode(r).map(|n| n.as_bytes().to_vec()))
                .collect()
        })
    })
}

impl Realm {
    fn jwk_field(&mut self, jwk: &Value, name: &str) -> RuntimeResult<Vec<u8>> {
        let v = self.read_property(jwk, &name.into())?;
        let data = self.as_string(v)?.to_string_lossy();
        if data.len() > 2048 {
            return self.crypto_failure("DataError", "Key member is too large");
        }
        base64_url_decode(&data)
    }
    pub(super) fn import_pair_jwk(
        &mut self,
        jwk: &Value,
        name: &str,
        param: &str,
        extractable: bool,
        usages: &[String],
    ) -> RuntimeResult<(&'static str, Vec<u8>)> {
        let ec_key = name.starts_with("EC");
        let kind = if ec_key { "EC" } else { "RSA" };
        let usage = if matches!(name, "ECDH" | "RSA-OAEP") {
            "enc"
        } else {
            "sig"
        };
        let alg = self.read_property(jwk, &"alg".into())?;
        let purpose = self.read_property(jwk, &"use".into())?;
        if self.read_property(jwk, &"kty".into())? != Value::String(kind.into())
            || (purpose != Value::Undefined && purpose != Value::String(usage.into()))
            || (alg != Value::Undefined
                && jose(name, param).is_some_and(|s| alg != Value::String(s.as_str().into())))
        {
            return self.crypto_failure("DataError", "Incompatible JWK metadata");
        }
        self.validate_jwk_permissions(jwk, extractable, usages)?;
        let d = self.read_property(jwk, &"d".into())?;
        let private = d != Value::Undefined;
        let d = if private {
            let value = self.as_string(d)?.to_string_lossy();
            if value.len() > 2048 {
                return self.crypto_failure("DataError", "Private key is too large");
            }
            base64_url_decode(&value)?
        } else {
            vec![]
        };
        if ec_key {
            if self.read_property(jwk, &"crv".into())? != Value::String(param.into()) {
                return self.crypto_failure("DataError", "JWK curve mismatch");
            }
            let x = self.jwk_field(jwk, "x")?;
            let y = self.jwk_field(jwk, "y")?;
            if x.len() != y.len() {
                return self.crypto_failure("DataError", "Invalid coordinates");
            }
            let point = [&[4u8][..], &x, &y].concat();
            if !private {
                return Ok(("raw", point));
            }
            let key = ec::PrivateKey::from_private_key(curve(param)?, &d).map_err(operation)?;
            if key.compute_public_key().map_err(operation)?.as_ref() != point {
                return self.crypto_failure("DataError", "Mismatched EC public key");
            }
            let der: Pkcs8V1Der<'_> = key.as_der().map_err(operation)?;
            return Ok(("pkcs8", der.as_ref().to_vec()));
        }
        let public_key = rsa::PublicKeyComponents {
            n: self.jwk_field(jwk, "n")?,
            e: self.jwk_field(jwk, "e")?,
        };
        if !private {
            let der: PublicKeyX509Der<'_> = public_key.as_der().map_err(operation)?;
            return Ok(("spki", der.as_ref().to_vec()));
        }
        if self.read_property(jwk, &"oth".into())? != Value::Undefined {
            return self.crypto_failure("NotSupportedError", "Multi-prime RSA is unsupported");
        }
        let components = rsa::KeyPairComponents {
            public_key,
            d,
            p: self.jwk_field(jwk, "p")?,
            q: self.jwk_field(jwk, "q")?,
            dP: self.jwk_field(jwk, "dp")?,
            dQ: self.jwk_field(jwk, "dq")?,
            qInv: self.jwk_field(jwk, "qi")?,
        };
        let pair = rsa::KeyPair::from_components(&components).map_err(operation)?;
        let der: Pkcs8V1Der<'_> = pair.as_der().map_err(operation)?;
        Ok(("pkcs8", der.as_ref().to_vec()))
    }

    pub(super) fn export_pair_jwk(&mut self, key: CryptoKey) -> RuntimeResult<Value> {
        let result = self.object(ObjectKind::Ordinary)?;
        let param = key.hash.as_deref().ok_or_else(|| operation(()))?;
        let private = key.private == Some(true);
        let ec_key = key.algorithm.starts_with("EC");
        let fields = if ec_key {
            let mut fields = Vec::new();
            let point = if private {
                let secret = ec::PrivateKey::from_private_key_der(curve(param)?, &key.bytes)
                    .map_err(operation)?;
                let d: EcPrivateKeyBin<'_> = secret.as_be_bytes().map_err(operation)?;
                fields.push(("d", d.as_ref().to_vec()));
                secret
                    .compute_public_key()
                    .map_err(operation)?
                    .as_ref()
                    .to_vec()
            } else {
                raw_point(&key.bytes)?
            };
            if point.first() != Some(&4) {
                return self.crypto_failure("DataError", "Expected uncompressed EC point");
            }
            let (x, y) = point[1..].split_at(point.len() / 2);
            fields.extend([("x", x.to_vec()), ("y", y.to_vec())]);
            self.create_data_property(result, "crv".into(), Value::String(param.into()))?;
            fields
        } else {
            let values = if private {
                let pair = rsa::KeyPair::from_pkcs8(&key.bytes).map_err(operation)?;
                let der: Pkcs8V1Der<'_> = pair.as_der().map_err(operation)?;
                private_components(der.as_ref()).map_err(operation)?
            } else {
                let public = rsa::PublicKey::from_der(&key.bytes).map_err(operation)?;
                let parts = rsa::PublicKeyComponents::<Vec<u8>>::from(&public);
                vec![parts.n, parts.e]
            };
            ["n", "e", "d", "p", "q", "dp", "dq", "qi"]
                .into_iter()
                .zip(values)
                .collect()
        };
        for (name, bytes) in fields {
            let text = base64_url_encode(&bytes);
            self.create_data_property(result, name.into(), Value::String(text.as_str().into()))?;
        }
        if !ec_key && let Some(alg) = jose(&key.algorithm, param) {
            self.create_data_property(result, "alg".into(), Value::String(alg.as_str().into()))?;
        }
        let ops = self.array_values(key.usages.iter().map(|s| Value::String(s.as_str().into())))?;
        self.create_data_property(result, "key_ops".into(), ops)?;
        self.create_data_property(result, "ext".into(), Value::Boolean(true))?;
        self.create_data_property(
            result,
            "kty".into(),
            Value::String(if ec_key { "EC" } else { "RSA" }.into()),
        )?;
        Ok(Value::Object(result))
    }
}

//! Verification of CRX3 packages downloaded from the Chrome Web Store.

use std::io::{self, Read};

use prost::Message;
use ring::signature;
use sha2::{Digest, Sha256};
use spki::{ObjectIdentifier, SubjectPublicKeyInfoRef};

use super::{MAX_PACKAGE_BYTES, invalid, read_u32};

const MAX_HEADER_BYTES: usize = 1024 * 1024;
const MAX_PROOFS: usize = 16;
const CONTEXT: &[u8] = b"CRX3 SignedData\0";
const RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const EC: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");

// SHA-256 of the production Chrome Web Store signing key's DER SPKI.
// Source: Chromium components/crx_file/crx_verifier.cc, kPublisherKeyHash.
const STORE_PUBLISHER: [u8; 32] = [
    0x61, 0xf7, 0xf2, 0xa6, 0xbf, 0xcf, 0x74, 0xcd, 0x0b, 0xc1, 0xfe, 0x24, 0x97, 0xcc, 0x9b, 0x04,
    0x25, 0x4c, 0x65, 0x8f, 0x79, 0xf2, 0x14, 0x53, 0x92, 0x86, 0x7e, 0xa8, 0x36, 0x63, 0x67, 0xcf,
];

#[derive(Message)]
struct Header {
    #[prost(message, repeated, tag = "2")]
    rsa: Vec<Proof>,
    #[prost(message, repeated, tag = "3")]
    ecdsa: Vec<Proof>,
    #[prost(bytes, tag = "10000")]
    signed_data: Vec<u8>,
}

#[derive(Message)]
struct Proof {
    #[prost(bytes, tag = "1")]
    public_key: Vec<u8>,
    #[prost(bytes, tag = "2")]
    signature: Vec<u8>,
}

#[derive(Message)]
struct SignedData {
    #[prost(bytes, tag = "1")]
    id: Vec<u8>,
}

pub(super) fn header_length(reader: &mut impl Read) -> io::Result<usize> {
    let version = read_u32(&mut *reader)?;
    let length = read_u32(reader)? as usize;
    if version != 3 || !(1..=MAX_HEADER_BYTES).contains(&length) {
        return Err(invalid("invalid or unsupported CRX header"));
    }
    Ok(length)
}

pub(crate) fn verify_store(mut input: impl Read, expected_id: &str, size: u64) -> io::Result<()> {
    if size > MAX_PACKAGE_BYTES {
        return Err(invalid("CRX3 package exceeds 64 MiB"));
    }
    verify(&mut input, expected_id, size, &STORE_PUBLISHER)
}

fn verify(
    input: &mut impl Read,
    expected_id: &str,
    size: u64,
    publisher: &[u8; 32],
) -> io::Result<()> {
    let mut magic = [0; 4];
    input.read_exact(&mut magic)?;
    if &magic != b"Cr24" {
        return Err(invalid("package is not CRX3"));
    }
    let length = header_length(input)?;
    let archive_length = size
        .checked_sub(12 + length as u64)
        .filter(|length| *length >= 4)
        .ok_or_else(|| invalid("CRX3 package is missing its archive"))?;
    let mut encoded = vec![0; length];
    input.read_exact(&mut encoded)?;
    if encoded
        .windows(4)
        .any(|bytes| matches!(bytes, b"PK\x05\x06" | b"PK\x06\x06" | b"PK\x06\x07"))
    {
        return Err(invalid("invalid ZIP marker in CRX3 header"));
    }
    let header =
        Header::decode(encoded.as_slice()).map_err(|_| invalid("invalid CRX3 proof header"))?;
    let signed_data = SignedData::decode(header.signed_data.as_slice())
        .map_err(|_| invalid("invalid CRX3 signed header"))?;
    let signed_id: [u8; 16] = signed_data
        .id
        .as_slice()
        .try_into()
        .map_err(|_| invalid("invalid CRX3 extension ID"))?;
    if extension_id(&signed_id) != expected_id {
        return Err(invalid(
            "CRX3 extension ID does not match the store listing",
        ));
    }
    if header.rsa.len() + header.ecdsa.len() > MAX_PROOFS {
        return Err(invalid("too many CRX3 signatures"));
    }
    let proofs = header
        .rsa
        .iter()
        .map(|proof| (RSA, proof))
        .chain(header.ecdsa.iter().map(|proof| (EC, proof)));
    let mut developer = false;
    let mut signed_by_store = false;
    let mut verifiers = Vec::new();
    for (kind, proof) in proofs {
        let digest = Sha256::digest(&proof.public_key);
        developer |= digest[..16] == signed_id;
        signed_by_store |= digest.as_slice() == publisher;
        verifiers.push((
            signature_verifier(kind, &proof.public_key)?,
            proof.signature.as_slice(),
        ));
    }
    if !developer || !signed_by_store {
        return Err(invalid(
            "CRX3 developer or Chrome Web Store proof is missing",
        ));
    }
    let mut message = Vec::with_capacity(
        CONTEXT.len() + 4 + header.signed_data.len() + archive_length as usize + 1,
    );
    message.extend_from_slice(CONTEXT);
    message.extend_from_slice(&(header.signed_data.len() as u32).to_le_bytes());
    message.extend_from_slice(&header.signed_data);
    let archive_start = message.len();
    input.take(archive_length + 1).read_to_end(&mut message)?;
    let archive = &message[archive_start..];
    if archive.len() as u64 != archive_length || !archive.starts_with(b"PK\x03\x04") {
        return Err(invalid("invalid CRX3 ZIP payload"));
    }
    for (verifier, signature) in verifiers {
        verifier
            .verify(&message, signature)
            .map_err(|_| invalid("invalid CRX3 signature"))?;
    }
    Ok(())
}

fn signature_verifier(
    kind: ObjectIdentifier,
    der: &[u8],
) -> io::Result<signature::UnparsedPublicKey<&[u8]>> {
    let parsed =
        SubjectPublicKeyInfoRef::try_from(der).map_err(|_| invalid("invalid CRX3 public key"))?;
    let algorithm: &dyn signature::VerificationAlgorithm = match kind {
        RSA if parsed.algorithm.oids().ok() == Some((RSA, None)) => {
            &signature::RSA_PKCS1_2048_8192_SHA256
        }
        EC if parsed.algorithm.assert_oids(EC, P256).is_ok() => &signature::ECDSA_P256_SHA256_ASN1,
        _ => return Err(invalid("unsupported CRX3 key algorithm")),
    };
    let key = parsed
        .subject_public_key
        .as_bytes()
        .ok_or_else(|| invalid("invalid CRX3 public key"))?;
    Ok(signature::UnparsedPublicKey::new(algorithm, key))
}

fn extension_id(bytes: &[u8; 16]) -> String {
    bytes
        .iter()
        .flat_map(|byte| {
            [
                char::from(b'a' + (byte >> 4)),
                char::from(b'a' + (byte & 15)),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{rand::SystemRandom, signature::KeyPair};

    fn key_pair(rng: &SystemRandom) -> (signature::EcdsaKeyPair, Vec<u8>) {
        let algorithm = &signature::ECDSA_P256_SHA256_ASN1_SIGNING;
        let key = signature::EcdsaKeyPair::generate_pkcs8(algorithm, rng).unwrap();
        let key = signature::EcdsaKeyPair::from_pkcs8(algorithm, key.as_ref(), rng).unwrap();
        // DER wrapper for a P-256 uncompressed point.
        let mut spki = vec![
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
            0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        spki.extend_from_slice(key.public_key().as_ref());
        (key, spki)
    }

    fn package_bytes(header: &Header, archive: &[u8]) -> Vec<u8> {
        let header = header.encode_to_vec();
        let mut package = b"Cr24\x03\0\0\0".to_vec();
        package.extend_from_slice(&(header.len() as u32).to_le_bytes());
        package.extend(header);
        package.extend_from_slice(archive);
        package
    }

    #[test]
    fn checks_both_signatures_and_binds_the_payload_to_the_listing() {
        let rng = SystemRandom::new();
        let (developer, developer_key) = key_pair(&rng);
        let (publisher, publisher_key) = key_pair(&rng);
        let publisher_pin = Sha256::digest(&publisher_key).into();
        let developer_digest = Sha256::digest(&developer_key);
        let id: [u8; 16] = developer_digest[..16].try_into().unwrap();
        let expected = extension_id(&id);
        let archive = b"PK\x03\x04contents";
        let signed_data = SignedData { id: id.into() }.encode_to_vec();
        let mut signed = CONTEXT.to_vec();
        signed.extend_from_slice(&(signed_data.len() as u32).to_le_bytes());
        signed.extend_from_slice(&signed_data);
        signed.extend_from_slice(archive);
        let ecdsa = [(developer, developer_key), (publisher, publisher_key)]
            .into_iter()
            .map(|(pair, public_key)| Proof {
                public_key,
                signature: pair.sign(&rng, &signed).unwrap().as_ref().to_vec(),
            })
            .collect();
        let header = Header {
            ecdsa,
            signed_data,
            rsa: Vec::new(),
        };
        let bytes = package_bytes(&header, archive);
        assert!(
            verify(
                &mut bytes.as_slice(),
                &expected,
                bytes.len() as u64,
                &publisher_pin
            )
            .is_ok()
        );
        assert!(verify_store(bytes.as_slice(), &expected, bytes.len() as u64).is_err());
        let mut wrong = id;
        wrong[0] ^= 1;
        assert!(
            verify(
                &mut bytes.as_slice(),
                &extension_id(&wrong),
                bytes.len() as u64,
                &publisher_pin
            )
            .is_err()
        );

        let mut tampered = bytes;
        *tampered.last_mut().unwrap() ^= 1;
        assert!(
            verify(
                &mut tampered.as_slice(),
                &expected,
                tampered.len() as u64,
                &publisher_pin
            )
            .is_err()
        );

        let mut header = header;
        header.ecdsa[0].signature[0] ^= 1;
        let invalid_developer = package_bytes(&header, archive);
        assert!(
            verify(
                &mut invalid_developer.as_slice(),
                &expected,
                invalid_developer.len() as u64,
                &publisher_pin
            )
            .is_err()
        );
        header.ecdsa.remove(0);
        let missing_developer = package_bytes(&header, archive);
        assert!(
            verify(
                &mut missing_developer.as_slice(),
                &expected,
                missing_developer.len() as u64,
                &publisher_pin
            )
            .is_err()
        );
    }
}

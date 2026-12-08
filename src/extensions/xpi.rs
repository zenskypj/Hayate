//! Check AMO's detached CMS/JAR signature and its coverage of the ZIP archive.

use std::{
    collections::HashMap,
    io::{self, Read, Seek},
    sync::atomic::{AtomicBool, Ordering},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use cms::{
    cert::CertificateChoices,
    content_info::ContentInfo,
    signed_data::{SignedData, SignerIdentifier},
};
use rustls_pki_types::{CertificateDer, UnixTime, pem::PemObject};
use sha2::{Digest, Sha256};
use spki::{
    ObjectIdentifier,
    der::{Decode, Encode, Tag, Tagged, asn1::BitStringRef},
};
use zip::ZipArchive;

use super::invalid;

const SIGNING_FILES: [&str; 3] = [
    "META-INF/mozilla.rsa",
    "META-INF/mozilla.sf",
    "META-INF/manifest.mf",
];
const MAX_SIGNATURE_BYTES: u64 = 128 * 1024;
const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
const MAX_EXPANDED_BYTES: u64 = 256 * 1024 * 1024;
const SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const CMS_SIGNED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
const CMS_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
const CONTENT_TYPE: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.3");
const MESSAGE_DIGEST: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.4");
const RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const RSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.11");
const ECDSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
const COMMON_NAME: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.3");
const KEY_USAGE: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.29.15");
const CODE_SIGNING: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.3.3");

// Firefox security/manager/ssl/addons-public.pem. This trust anchor is scoped to AMO signatures.
const AMO_ROOT: &[u8] = include_bytes!("amo-root.pem");

pub(crate) fn verify_store<R: Read + Seek>(
    input: R,
    expected_id: &str,
    cancelled: &AtomicBool,
) -> io::Result<()> {
    let mut archive = ZipArchive::new(input).map_err(io::Error::other)?;
    if archive.offset() != 0 || archive.is_empty() || archive.len() > 32_768 {
        return Err(invalid("invalid XPI archive"));
    }
    archive
        .validate_header_consistency()
        .map_err(io::Error::other)?;
    let [block, signature_file, manifest] = [
        read_entry(&mut archive, SIGNING_FILES[0], MAX_SIGNATURE_BYTES)?,
        read_entry(&mut archive, SIGNING_FILES[1], MAX_SIGNATURE_BYTES)?,
        read_entry(&mut archive, SIGNING_FILES[2], MAX_MANIFEST_BYTES)?,
    ];
    verify_cms(&block, &signature_file, expected_id)?;
    verify_manifest(&mut archive, &signature_file, &manifest, cancelled)
}

fn read_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
    cap: u64,
) -> io::Result<Vec<u8>> {
    let entry = archive.by_name(path).map_err(io::Error::other)?;
    if !entry.is_file() || entry.is_symlink() || entry.size() > cap {
        return Err(invalid("invalid or oversized XPI signing file"));
    }
    let size = entry.size();
    let mut bytes = Vec::with_capacity(size as usize);
    entry.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(invalid("invalid XPI signing file length"));
    }
    Ok(bytes)
}

fn verify_cms(block: &[u8], content: &[u8], expected_id: &str) -> io::Result<()> {
    let bad_cms = |_| invalid("invalid XPI CMS signature block");
    let info = ContentInfo::from_der(block).map_err(bad_cms)?;
    if info.content_type != CMS_SIGNED_DATA {
        return Err(invalid("XPI signature block is not CMS SignedData"));
    }
    let signed = info.content.decode_as::<SignedData>().map_err(bad_cms)?;
    if signed.encap_content_info.econtent_type != CMS_DATA
        || signed.encap_content_info.econtent.is_some()
        || signed.signer_infos.0.len() != 1
    {
        return Err(invalid("XPI must have one detached CMS data signature"));
    }
    let signer = signed.signer_infos.0.iter().next().unwrap();
    let SignerIdentifier::IssuerAndSerialNumber(identity) = &signer.sid else {
        return Err(invalid("unsupported XPI CMS signer identifier"));
    };
    if signer.digest_alg.oid != SHA256
        || !signed
            .digest_algorithms
            .iter()
            .any(|algorithm| algorithm.oid == SHA256)
    {
        return Err(invalid("XPI CMS signature does not use SHA-256"));
    }
    let algorithm = match signer.signature_algorithm.oid {
        RSA | RSA_SHA256 => webpki::ring::RSA_PKCS1_2048_8192_SHA256,
        ECDSA_SHA256 => webpki::ring::ECDSA_P256_SHA256,
        _ => return Err(invalid("unsupported XPI CMS signature algorithm")),
    };
    let attributes = signer
        .signed_attrs
        .as_ref()
        .ok_or_else(|| invalid("missing XPI CMS signed attributes"))?;
    let attribute = |oid| {
        let mut matches = attributes.iter().filter(|attribute| attribute.oid == oid);
        let first = matches
            .next()
            .filter(|attribute| attribute.values.len() == 1);
        if matches.next().is_some() {
            return None;
        }
        first.and_then(|attribute| attribute.values.iter().next())
    };
    if attribute(CONTENT_TYPE).and_then(|value| value.decode_as::<ObjectIdentifier>().ok())
        != Some(CMS_DATA)
        || !attribute(MESSAGE_DIGEST).is_some_and(|value| {
            value.tag() == Tag::OctetString && value.value() == Sha256::digest(content).as_slice()
        })
    {
        return Err(invalid(
            "XPI CMS signature does not match the signature file",
        ));
    }
    let certificates = signed
        .certificates
        .as_ref()
        .filter(|set| set.0.len() <= 16)
        .ok_or_else(|| invalid("missing or oversized XPI signing certificate chain"))?;
    let mut leaf = None;
    let mut intermediates = Vec::new();
    for choice in certificates.0.iter() {
        let CertificateChoices::Certificate(cert) = choice else {
            continue;
        };
        let fields = &cert.tbs_certificate;
        let der = CertificateDer::from(cert.to_der().map_err(bad_cms)?);
        if fields.issuer != identity.issuer || fields.serial_number != identity.serial_number {
            intermediates.push(der);
            continue;
        }
        if leaf.is_some() {
            return Err(invalid("ambiguous XPI signer certificate"));
        }
        let mut names = fields
            .subject
            .0
            .iter()
            .flat_map(|rdn| rdn.0.iter())
            .filter(|attribute| attribute.oid == COMMON_NAME);
        let name = names.next().filter(|field| {
            matches!(
                field.value.tag(),
                Tag::Utf8String | Tag::PrintableString | Tag::Ia5String
            )
        });
        if names.next().is_some()
            || name.is_none_or(|field| field.value.value() != expected_id.as_bytes())
        {
            return Err(invalid(
                "XPI signer ID does not match the Firefox Add-ons listing",
            ));
        }
        let usage = fields
            .extensions
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|extension| extension.extn_id == KEY_USAGE)
            .and_then(|extension| BitStringRef::from_der(extension.extn_value.as_bytes()).ok());
        if !usage.is_some_and(|bits| {
            bits.raw_bytes()
                .first()
                .is_some_and(|byte| byte & 0x80 != 0)
        }) {
            return Err(invalid(
                "XPI signer certificate does not allow digital signatures",
            ));
        }
        leaf = Some(der);
    }
    let leaf = leaf.ok_or_else(|| invalid("missing XPI signer certificate"))?;
    let signer_cert = webpki::EndEntityCert::try_from(&leaf)
        .map_err(|_| invalid("invalid XPI signer certificate"))?;
    let root = CertificateDer::from_pem_slice(AMO_ROOT).map_err(io::Error::other)?;
    let anchor = webpki::anchor_from_trusted_cert(&root).map_err(io::Error::other)?;
    signer_cert
        .verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &[anchor],
            &intermediates,
            UnixTime::now(),
            webpki::KeyUsage::required(CODE_SIGNING.as_bytes()),
            None,
            None,
        )
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid AMO certificate chain: {error}"),
            )
        })?;
    let attributes = attributes.to_der().map_err(bad_cms)?;
    signer_cert
        .verify_signature(algorithm, &attributes, signer.signature.as_bytes())
        .map_err(|_| invalid("invalid XPI CMS signature"))
}

fn verify_manifest<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    signature_file: &[u8],
    manifest: &[u8],
    cancelled: &AtomicBool,
) -> io::Result<()> {
    let signature_sections = sections(signature_file)?;
    if signature_sections
        .first()
        .and_then(|section| section.get("signature-version"))
        .map(String::as_str)
        != Some("1.0")
        || signature_sections
            .first()
            .and_then(|section| digest(section.get("sha256-digest-manifest")))
            != Some(Sha256::digest(manifest).into())
    {
        return Err(invalid("XPI signature file does not cover the manifest"));
    }
    let sections = sections(manifest)?;
    if sections
        .first()
        .and_then(|section| section.get("manifest-version"))
        .map(String::as_str)
        != Some("1.0")
    {
        return Err(invalid("invalid XPI JAR manifest"));
    }
    let mut entries = HashMap::new();
    for section in sections.iter().skip(1) {
        let name = section
            .get("name")
            .ok_or_else(|| invalid("missing XPI manifest entry name"))?;
        let signature = digest(section.get("sha256-digest"))
            .ok_or_else(|| invalid("missing XPI entry SHA-256"))?;
        if entries.insert(name.as_str(), signature).is_some() {
            return Err(invalid("duplicate XPI manifest entry"));
        }
    }
    if !entries.contains_key("manifest.json") {
        return Err(invalid("unsigned XPI extension manifest"));
    }
    let mut remaining = MAX_EXPANDED_BYTES;
    let mut buffer = [0; 64 * 1024];
    for index in 0..archive.len() {
        check_cancelled(cancelled)?;
        let mut entry = archive.by_index(index).map_err(io::Error::other)?;
        let path =
            std::str::from_utf8(entry.name_raw()).map_err(|_| invalid("invalid XPI entry name"))?;
        let clean = path.strip_suffix('/').unwrap_or(path);
        if clean.is_empty()
            || clean.contains(['\\', ':', '\0'])
            || clean.split('/').any(|part| matches!(part, "" | "." | ".."))
            || entry.is_symlink()
        {
            return Err(invalid("unsafe XPI entry path"));
        }
        if entry.is_dir() {
            if entry.size() != 0 {
                return Err(invalid("invalid XPI directory entry"));
            }
            continue;
        }
        if SIGNING_FILES.contains(&path) {
            continue;
        }
        let expected = entries
            .remove(path)
            .ok_or_else(|| invalid("unsigned XPI file"))?;
        let size = entry.size();
        remaining = remaining
            .checked_sub(size)
            .ok_or_else(|| invalid("XPI expanded size exceeds limit"))?;
        let mut reader = (&mut entry).take(size + 1);
        let mut hasher = Sha256::new();
        let mut bytes = 0;
        loop {
            check_cancelled(cancelled)?;
            let count = reader.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            bytes += count as u64;
            hasher.update(&buffer[..count]);
        }
        if bytes != size || <[u8; 32]>::from(hasher.finalize()) != expected {
            return Err(invalid("XPI entry SHA-256 does not match the manifest"));
        }
    }
    if !entries.is_empty() {
        return Err(invalid("XPI archive is missing signed entries"));
    }
    Ok(())
}

fn check_cancelled(cancelled: &AtomicBool) -> io::Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "XPI verification was cancelled",
        ));
    }
    Ok(())
}

fn digest(encoded: Option<&String>) -> Option<[u8; 32]> {
    STANDARD.decode(encoded?).ok()?.try_into().ok()
}

fn sections(bytes: &[u8]) -> io::Result<Vec<HashMap<String, String>>> {
    let mut sections = Vec::new();
    let mut section = HashMap::new();
    let mut header = Vec::<u8>::new();
    let flush = |header: &mut Vec<u8>, section: &mut HashMap<String, String>| {
        if header.is_empty() {
            return Ok(());
        }
        let text =
            std::str::from_utf8(header).map_err(|_| invalid("invalid XPI manifest encoding"))?;
        let (key, value) = text
            .split_once(": ")
            .ok_or_else(|| invalid("invalid XPI manifest header"))?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || section
                .insert(key.to_ascii_lowercase(), value.to_owned())
                .is_some()
        {
            return Err(invalid("invalid or duplicate XPI manifest header"));
        }
        header.clear();
        Ok(())
    };
    for raw in bytes.split(|&byte| byte == b'\n') {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        if let Some(part) = line.strip_prefix(b" ") {
            if header.is_empty() {
                return Err(invalid("unexpected XPI manifest continuation"));
            }
            header.extend_from_slice(part);
        } else {
            flush(&mut header, &mut section)?;
            if line.is_empty() {
                if !section.is_empty() {
                    sections.push(std::mem::take(&mut section));
                }
            } else {
                header.extend_from_slice(line);
            }
        }
    }
    flush(&mut header, &mut section)?;
    if !section.is_empty() {
        sections.push(section);
    }
    Ok(sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn fixture(entries: &[(&str, &[u8])]) -> ZipArchive<Cursor<Vec<u8>>> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, payload) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(payload).unwrap();
        }
        ZipArchive::new(writer.finish().unwrap()).unwrap()
    }

    #[test]
    fn authenticates_every_xpi_entry_and_rejects_unsigned_or_modified_files() {
        let verified = b"{}";
        let manifest = format!(
            "Manifest-Version: 1.0\r\n\r\nName: manifest.json\r\nSHA256-Digest: \r\n {}\r\n\r\n",
            STANDARD.encode(Sha256::digest(verified))
        );
        let signature = format!(
            "Signature-Version: 1.0\nSHA256-Digest-Manifest: {}\n\n",
            STANDARD.encode(Sha256::digest(manifest.as_bytes()))
        );
        let cancel = AtomicBool::new(false);
        let check = |entries: &[(&str, &[u8])], manifest: &[u8]| {
            verify_manifest(
                &mut fixture(entries),
                signature.as_bytes(),
                manifest,
                &cancel,
            )
        };
        assert!(check(&[("manifest.json", verified)], manifest.as_bytes()).is_ok());
        assert!(check(&[("manifest.json", b"[]")], manifest.as_bytes()).is_err());
        assert!(check(&[], manifest.as_bytes()).is_err());
        assert!(
            check(
                &[("manifest.json", verified), ("payload.js", b"unsigned")],
                manifest.as_bytes()
            )
            .is_err()
        );
        assert!(check(&[("manifest.json", verified)], b"Manifest-Version: 1.0\n").is_err());
    }

    #[test]
    fn rejects_ambiguous_jar_headers() {
        assert!(sections(b"SHA256-Digest: first\nsha256-digest: second\n").is_err());
        assert!(sections(b" continued without a header\n").is_err());
    }
}

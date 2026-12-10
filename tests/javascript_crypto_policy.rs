//! Web Crypto key policy regressions. The primitive operations use real ring
//! implementations; rejecting the wrong key must happen before invoking them.
use hayate::js::{Limits, ScriptPage, Value};

fn check(source: &str) {
    let mut page = ScriptPage::parse("<!doctype html><body></body>", Limits::default());
    let script = format!(
        r#"let result;
        async function rejects(promise, name) {{
            try {{ await promise; return false; }}
            catch (error) {{ return error.name === name; }}
        }}
        (async () => {{ {source} }})().then(
            value => {{ result = value; }},
            error => {{ result = String(error.name) + ': ' + String(error.message); }}
        );"#,
    );
    page.evaluate(&script).unwrap();
    assert_eq!(page.evaluate("result").unwrap(), Value::Boolean(true));
}

#[test]
fn aes_gcm_round_trip_keeps_usage_and_algorithm_boundaries() {
    check(
        r#"
        const bytes = new Uint8Array(16), iv = new Uint8Array(12);
        const message = new Uint8Array([0, 1, 254, 255]);
        const encrypt = await crypto.subtle.importKey('raw', bytes, 'aEs-GcM', false, ['encrypt']);
        const decrypt = await crypto.subtle.importKey('raw', bytes, 'AES-GCM', false, ['decrypt']);
        const encrypted = await crypto.subtle.encrypt({name:'AES-GCM', iv}, encrypt, message);
        const decrypted = await crypto.subtle.decrypt({name:'AES-GCM', iv}, decrypt, encrypted);
        const plain = new Uint8Array(decrypted);
        const deniedEncrypt = await rejects(crypto.subtle.encrypt({name:'AES-GCM', iv}, decrypt, message), 'InvalidAccessError');
        const deniedDecrypt = await rejects(crypto.subtle.decrypt({name:'AES-GCM', iv}, encrypt, encrypted), 'InvalidAccessError');
        const hmac = await crypto.subtle.importKey('raw', bytes, {name:'HMAC',hash:'SHA-256'}, false, ['sign']);
        const mismatch = await rejects(crypto.subtle.encrypt({name:'AES-GCM', iv}, hmac, message), 'InvalidAccessError');
        return plain.length === 4 && plain[2] === 254 && deniedEncrypt && deniedDecrypt && mismatch;
    "#,
    );
}

#[test]
fn modifying_crypto_key_public_properties_cannot_grant_privileges() {
    check(
        r#"
        const key = await crypto.subtle.importKey('raw', new Uint8Array(16), 'AES-GCM', false, ['decrypt']);
        key.usages.push('encrypt'); key.extractable = true; key.algorithm.name = 'HMAC';
        return await rejects(crypto.subtle.encrypt({name:'AES-GCM',iv:new Uint8Array(12)}, key, new Uint8Array(1)), 'InvalidAccessError') &&
            await rejects(crypto.subtle.exportKey('raw', key), 'InvalidAccessError') &&
            await rejects(crypto.subtle.sign('HMAC', key, new Uint8Array(1)), 'InvalidAccessError');
    "#,
    );
}

#[test]
fn key_import_rejects_invalid_algorithm_usage_and_key_material() {
    check(
        r#"
        const raw = new Uint8Array(16);
        const tests = [
            [crypto.subtle.importKey('raw', raw, 'made-up', false, ['encrypt']), 'NotSupportedError'],
            [crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['sign']), 'SyntaxError'],
            [crypto.subtle.importKey('raw', raw, 'AES-GCM', false, []), 'SyntaxError'],
            [crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['made-up']), 'TypeError'],
            [crypto.subtle.importKey('raw', new Uint8Array(15), 'AES-GCM', false, ['encrypt']), 'DataError'],
            [crypto.subtle.importKey('raw', new Uint8Array(0), {name:'HMAC',hash:'SHA-256'}, false, ['sign']), 'DataError'],
            [crypto.subtle.importKey('raw', raw, {name:'HMAC',hash:'made-up'}, false, ['sign']), 'NotSupportedError'],
            [crypto.subtle.importKey('raw', raw, {name:'HMAC'}, false, ['sign']), 'TypeError'],
            [crypto.subtle.importKey('raw', raw, {name:'HMAC',hash:'SHA-256',length:256}, false, ['sign']), 'DataError'],
            [crypto.subtle.generateKey({name:'AES-GCM',length:120}, false, ['encrypt']), 'OperationError'],
            [crypto.subtle.generateKey({name:'AES-GCM'}, false, ['encrypt']), 'TypeError']
        ];
        for (const [promise, name] of tests) { if (!(await rejects(promise, name))) return false; }
        return true;
    "#,
    );
}

#[test]
fn hmac_uses_the_key_hash_and_hash_block_size_defaults() {
    check(
        r#"
        const key = await crypto.subtle.generateKey({name:'HMAC',hash:'sha-256'}, true, new Set(['sign','verify']));
        const large = await crypto.subtle.generateKey({name:'HMAC',hash:'SHA-512'}, false, ['sign']);
        const data = new Uint8Array([1,2,3]);
        const signature = await crypto.subtle.sign({name:'HMAC', get hash() { throw new Error('must not read'); }}, key, data);
        key.algorithm.hash.name = 'SHA-512';
        return key.algorithm.length === 512 && large.algorithm.length === 1024 && signature.byteLength === 32 &&
            await crypto.subtle.verify('HMAC', key, signature, data);
    "#,
    );
}

#[test]
fn hmac_sign_and_verify_have_separate_permissions() {
    check(
        r#"
        const raw = new Uint8Array([1,2,3]);
        const sign = await crypto.subtle.importKey('raw', raw, {name:'HMAC',hash:'SHA-256'}, false, ['sign']);
        const verify = await crypto.subtle.importKey('raw', raw, {name:'HMAC',hash:'SHA-256'}, false, ['verify']);
        const data = new Uint8Array([4,5]);
        const signature = await crypto.subtle.sign('HMAC', sign, data);
        return await crypto.subtle.verify('HMAC', verify, signature, data) &&
            await rejects(crypto.subtle.sign('HMAC', verify, data), 'InvalidAccessError') &&
            await rejects(crypto.subtle.verify('HMAC', sign, signature, data), 'InvalidAccessError');
    "#,
    );
}

#[test]
fn jwk_round_trip_preserves_algorithm_usages_and_extraction_policy() {
    check(
        r#"
        const key = await crypto.subtle.generateKey({name:'AES-GCM',length:128}, true, ['encrypt','decrypt']);
        const jwk = await crypto.subtle.exportKey('jwk', key);
        const restored = await crypto.subtle.importKey('jwk', jwk, 'AES-GCM', false, ['decrypt']);
        const hmac = await crypto.subtle.generateKey({name:'HMAC',hash:'SHA-384'}, true, ['sign']);
        const hmacJwk = await crypto.subtle.exportKey('jwk', hmac);
        return jwk.kty === 'oct' && jwk.alg === 'A128GCM' && jwk.ext === true &&
            jwk.key_ops.join(',') === 'encrypt,decrypt' && restored.usages.join(',') === 'decrypt' &&
            hmacJwk.alg === 'HS384' && hmacJwk.key_ops.join(',') === 'sign';
    "#,
    );
}

#[test]
fn jwk_import_rejects_contradictory_metadata() {
    check(
        r#"
        const base = {kty:'oct',k:'AAAAAAAAAAAAAAAAAAAAAA',alg:'A128GCM',key_ops:['encrypt'],ext:true};
        const invalid = [
            {...base,kty:'RSA'}, {...base,alg:'A256GCM'}, {...base,use:'sig'},
            {...base,key_ops:['decrypt']}, {...base,key_ops:['encrypt','encrypt']},
            {...base,ext:false}, {...base,k:'%%%'}
        ];
        for (const jwk of invalid) {
            if (!(await rejects(crypto.subtle.importKey('jwk', jwk, 'AES-GCM', true, ['encrypt']), 'DataError'))) return false;
        }
        return true;
    "#,
    );
}

#[test]
fn pbkdf2_enforces_base_and_derived_key_contracts() {
    check(
        r#"
        const raw = new TextEncoder().encode('password');
        const algorithm = {name:'PBKDF2',hash:'SHA-256',salt:new Uint8Array([1,2]),iterations:2};
        const bitsOnly = await crypto.subtle.importKey('raw', raw, 'PBKDF2', false, ['deriveBits']);
        const keyOnly = await crypto.subtle.importKey('raw', raw, 'PBKDF2', false, ['deriveKey']);
        const key = await crypto.subtle.deriveKey(algorithm, keyOnly, {name:'AES-GCM',length:128}, false, ['decrypt']);
        const bits = await crypto.subtle.deriveBits(algorithm, bitsOnly, 128);
        return key.algorithm.name === 'AES-GCM' && key.usages[0] === 'decrypt' && bits.byteLength === 16 &&
            await rejects(crypto.subtle.deriveBits(algorithm, keyOnly, 128), 'InvalidAccessError') &&
            await rejects(crypto.subtle.deriveKey(algorithm, bitsOnly, {name:'AES-GCM',length:128}, false, ['encrypt']), 'InvalidAccessError') &&
            await rejects(crypto.subtle.deriveKey(algorithm, keyOnly, {name:'AES-GCM',length:128}, false, ['sign']), 'SyntaxError') &&
            await rejects(crypto.subtle.importKey('raw', raw, 'PBKDF2', true, ['deriveBits']), 'SyntaxError') &&
            await rejects(crypto.subtle.deriveBits(algorithm, bitsOnly, 7), 'OperationError') &&
            await rejects(crypto.subtle.deriveBits({...algorithm,iterations:0}, bitsOnly, 128), 'OperationError') &&
            await rejects(crypto.subtle.deriveBits({...algorithm,hash:'unknown'}, bitsOnly, 128), 'NotSupportedError');
    "#,
    );
}

#[test]
fn crypto_algorithm_getter_errors_are_not_silently_replaced_with_defaults() {
    check(
        r#"
        const algorithm = {name:'HMAC', get hash() { throw new RangeError('hash getter'); }};
        return await rejects(crypto.subtle.importKey('raw', new Uint8Array([1]), algorithm, false, ['sign']), 'RangeError') &&
            await rejects(crypto.subtle.generateKey({name:'AES-GCM',get length() { throw new RangeError('length getter'); }}, false, ['encrypt']), 'RangeError');
    "#,
    );
}

//! Read exported website logins without writing a plaintext copy.

use std::{
    io::{Cursor, Read},
    path::Path,
};

use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

use super::password_vault::{Credential, Result, storage_origin};

pub(super) const LIMIT: usize = 16 * 1024 * 1024;
const MAX_RECORDS: usize = 20_000;

#[derive(Default)]
pub(super) struct Import {
    pub entries: Vec<Credential>,
    pub skipped: usize,
    pub format: &'static str,
}

impl Import {
    fn add(
        &mut self,
        name: &str,
        login: &str,
        password: &str,
        urls: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Result<()> {
        if password.is_empty()
            || password.len() > 65_536
            || login.len() > 4096
            || name.len() > 4096
            || [name, login, password]
                .iter()
                .any(|value| value.contains('\0'))
        {
            self.skipped += 1;
            return Ok(());
        }
        let mut origins = Vec::new();
        for address in urls {
            if let Some(origin) = storage_origin(address.as_ref().trim())
                && !origins.contains(&origin)
            {
                if self.entries.len() + origins.len() >= MAX_RECORDS {
                    return Err(crate::ui!(
                        "一度に取り込めるログインは最大20,000件です。",
                        "Import up to 20,000 logins at once."
                    )
                    .into());
                }
                origins.push(origin);
            }
        }
        if origins.is_empty() {
            self.skipped += 1;
        }
        self.entries
            .extend(origins.into_iter().map(|origin| Credential {
                origin,
                name: name.to_owned(),
                login: login.to_owned(),
                password: password.to_owned(),
            }));
        Ok(())
    }
}

pub(super) fn file(path: &Path) -> Result<Import> {
    if !path.is_file() {
        return Err(crate::ui!(
            "通常のローカルファイルを選んでください。",
            "Choose a regular local file."
        )
        .into());
    }
    let file = std::fs::File::open(path)
        .map_err(|_| crate::ui!("ファイルを開けませんでした。", "Could not open file."))?;
    let raw = limited(file)?;
    if raw.starts_with(b"PK\x03\x04") {
        let mut archive = zip::ZipArchive::new(Cursor::new(&*raw)).map_err(|_| {
            crate::ui!(
                "1Password のアーカイブを読み込めませんでした。",
                "Could not read 1Password archive."
            )
        })?;
        let entry = archive.by_name("export.data").map_err(|_| {
            crate::ui!(
                "1Password の 1PUX に export.data が見つかりません。",
                "Missing export.data in 1Password 1PUX archive."
            )
        })?;
        let content = limited(entry)?;
        let export = parse(&decode(&content)?)?;
        if export.format != "1Password" {
            return Err(crate::ui!(
                "このアーカイブは 1Password の 1PUX 形式ではありません。",
                "This is not a 1Password 1PUX archive."
            )
            .into());
        }
        Ok(export)
    } else {
        parse(&decode(&raw)?)
    }
}

fn limited(source: impl Read) -> Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::new());
    source
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| crate::ui!("ファイルを読み込めませんでした。", "Could not read file."))?;
    if bytes.len() > LIMIT {
        return Err(crate::ui!(
            "取り込みファイルは16 MiB以下にしてください。",
            "Import files must be 16 MiB or smaller."
        )
        .into());
    }
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<Zeroizing<String>> {
    let (text, invalid) = match bytes {
        [0xff, 0xfe, rest @ ..] => encoding_rs::UTF_16LE.decode_without_bom_handling(rest),
        [0xfe, 0xff, rest @ ..] => encoding_rs::UTF_16BE.decode_without_bom_handling(rest),
        _ => encoding_rs::UTF_8
            .decode_without_bom_handling(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)),
    };
    let text = Zeroizing::new(text.into_owned());
    if invalid {
        Err(
            crate::ui!("文字コードを読み取れません。UTF-8 または BOM 付き UTF-16 のファイルを使用してください。", "Unknown encoding. Use UTF-8 or UTF-16 with a BOM.")
                .into(),
        )
    } else {
        Ok(text)
    }
}

pub(super) fn parse(input: &str) -> Result<Import> {
    if input.len() > LIMIT {
        return Err(crate::ui!(
            "取り込みテキストは16 MiB以下にしてください。",
            "Import text must be 16 MiB or smaller."
        )
        .into());
    }
    let input = input.trim_start_matches('\u{feff}').trim_start();
    match input.trim_start().chars().next() {
        Some('{' | '[') => json(input),
        Some('<') => keepass(input),
        None => Err(crate::ui!("取り込む内容が空です。", "Nothing to import.").into()),
        _ => table(input),
    }
}

type Row = Vec<Zeroizing<String>>;

struct Table<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    separator: char,
}

impl Table<'_> {
    fn row(&mut self) -> Result<Option<Row>> {
        if self.chars.peek().is_none() {
            return Ok(None);
        }
        let mut row = Vec::new();
        loop {
            if row.len() >= 128 {
                return Err(crate::ui!(
                    "CSV / TSV の列数が上限を超えています。",
                    "Too many CSV / TSV columns."
                )
                .into());
            }
            let mut field = Zeroizing::new(String::new());
            if self.chars.next_if_eq(&'"').is_some() {
                loop {
                    match self.chars.next() {
                        Some('"') if self.chars.next_if_eq(&'"').is_some() => field.push('"'),
                        Some('"') => break,
                        Some(ch) => field.push(ch),
                        None => {
                            return Err(crate::ui!(
                                "CSV / TSV に閉じられていない引用符があります。",
                                "Unclosed quote in CSV / TSV."
                            )
                            .into());
                        }
                    }
                }
            } else {
                while let Some(ch) = self
                    .chars
                    .next_if(|ch| !matches!(ch, '\r' | '\n') && *ch != self.separator)
                {
                    field.push(ch);
                }
            }
            row.push(field);
            match self.chars.next() {
                Some(ch) if ch == self.separator => {}
                Some('\r') => {
                    self.chars.next_if_eq(&'\n');
                    break;
                }
                Some('\n') | None => break,
                _ => {
                    return Err(crate::ui!(
                        "CSV / TSV の項目区切りを読み取れません。",
                        "Unknown CSV / TSV delimiter."
                    )
                    .into());
                }
            }
        }
        Ok(Some(row))
    }
}

fn table(input: &str) -> Result<Import> {
    let mut columns = None;
    for separator in [',', '\t', ';'] {
        let mut reader = Table {
            chars: input.chars().peekable(),
            separator,
        };
        let Ok(Some(header)) = reader.row() else {
            continue;
        };
        let headers: Vec<_> = header
            .iter()
            .map(|value| value.trim().to_lowercase().replace([' ', '-', '_'], ""))
            .collect();
        let find = |labels: &[&str]| {
            headers
                .iter()
                .position(|value| labels.contains(&value.as_str()))
        };
        let url = find(&[
            "url",
            "website",
            "origin",
            "hostname",
            "loginuri",
            "site",
            "loginurl",
            "websiteurl",
            "webサイト",
            "ウェブサイト",
            "サイト",
        ]);
        let password = find(&[
            "password",
            "loginpassword",
            "pass",
            "loginpass",
            "パスワード",
        ]);
        if let (Some(url), Some(password)) = (url, password) {
            let name = find(&[
                "name",
                "title",
                "label",
                "displayname",
                crate::ui!("名前", "Name"),
                "タイトル",
            ]);
            let login = find(&[
                "username",
                "loginusername",
                "loginname",
                "user",
                "login",
                "email",
                "userid",
                "account",
                "ユーザー名",
                "ユーザーid",
                "ログインid",
                "id",
            ]);
            let type_column = headers
                .iter()
                .any(|value| value == "loginuri")
                .then(|| find(&["type"]))
                .flatten();
            columns = Some((reader, url, password, name, login, type_column));
            break;
        }
    }
    let Some((mut reader, url, password, name, login, type_column)) = columns else {
        return Err(crate::ui!(
            "URL とパスワードの列を含む CSV / TSV を選んでください。",
            "Choose a CSV / TSV with URL and password columns."
        )
        .into());
    };
    let mut output = Import {
        format: "CSV / TSV",
        ..Import::default()
    };
    let mut records = 0;
    while let Some(row) = reader.row()? {
        if row.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        records += 1;
        if records > MAX_RECORDS {
            return Err(crate::ui!(
                "一度に取り込める行は最大20,000件です。",
                "Import up to 20,000 rows at once."
            )
            .into());
        }
        let value = |index: usize| row.get(index).map_or("", |cell| cell.as_str());
        if type_column.is_some_and(|index| !value(index).trim().eq_ignore_ascii_case("login")) {
            output.skipped += 1;
            continue;
        }
        let urls = value(url);
        if type_column.is_some() {
            output.add(
                name.map_or("", value),
                login.map_or("", value),
                value(password),
                urls.split([',', '\n']),
            )?;
        } else {
            output.add(
                name.map_or("", value),
                login.map_or("", value),
                value(password),
                [urls],
            )?;
        }
    }
    Ok(output)
}

struct SecretJson(Value);

impl Drop for SecretJson {
    fn drop(&mut self) {
        fn clear(value: &mut Value) {
            match value {
                Value::String(text) => text.zeroize(),
                Value::Object(values) => values.values_mut().for_each(clear),
                Value::Array(values) => values.iter_mut().for_each(clear),
                _ => {}
            }
        }
        clear(&mut self.0);
    }
}

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn values<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn json(input: &str) -> Result<Import> {
    let parsed = SecretJson(serde_json::from_str(input).map_err(|_| {
        crate::ui!(
            "JSON ファイルの形式が正しくありません。",
            "Invalid JSON file."
        )
    })?);
    let root = &parsed.0;
    if root.get("encrypted").and_then(Value::as_bool) == Some(true) {
        return Err(crate::ui!("暗号化されたエクスポートです。元のアプリから暗号化されていない書き出しファイルを作成してください。", "Encrypted export. Create an unencrypted export in the original app.").into());
    }
    let mut out = Import::default();
    if root.get("accounts").is_some_and(Value::is_array) {
        out.format = "1Password";
        for item in values(root, "accounts")
            .flat_map(|account| values(account, "vaults"))
            .flat_map(|vault| values(vault, "items"))
        {
            let Some(overview) = item.get("overview") else {
                out.skipped += 1;
                continue;
            };
            let details = item.get("details").unwrap_or(&Value::Null);
            let designation = |name| {
                values(details, "loginFields")
                    .find(|field| string(field, "designation") == name)
                    .map_or("", |field| string(field, "value"))
            };
            let password = designation("password");
            let password = if password.is_empty() && string(item, "categoryUuid") == "005" {
                string(details, "password")
            } else {
                password
            };
            out.add(
                string(overview, "title"),
                designation("username"),
                password,
                std::iter::once(string(overview, "url"))
                    .chain(values(overview, "urls").map(|value| string(value, "url"))),
            )?;
        }
    } else if root.get("items").is_some_and(Value::is_array) {
        out.format = "Bitwarden";
        for item in values(root, "items") {
            if item
                .get("deletedDate")
                .is_some_and(|value| !value.is_null())
            {
                out.skipped += 1;
                continue;
            }
            let Some(login) = item.get("login").filter(|login| login.is_object()) else {
                out.skipped += 1;
                continue;
            };
            out.add(
                string(item, "name"),
                string(login, "username"),
                string(login, "password"),
                values(login, "uris").map(|uri| string(uri, "uri")),
            )?;
        }
    } else {
        let Some(rows) = root.as_array().or_else(|| root.get("logins")?.as_array()) else {
            return Err(crate::ui!(
                "対応しているパスワード書き出し JSON 形式ではありません。",
                "Unsupported password export JSON format."
            )
            .into());
        };
        if !rows.is_empty()
            && rows
                .iter()
                .all(|entry| entry.get("encryptedPassword").is_some())
        {
            return Err(crate::ui!("ブラウザ内部の暗号化ファイルです。ブラウザのパスワード管理画面から CSV に書き出してください。", "Encrypted browser database. Export a CSV from the password manager instead.").into());
        }
        if !rows.is_empty() && !rows.iter().any(|entry| entry.get("password").is_some()) {
            return Err(crate::ui!(
                "JSON に書き出されたパスワードが見つかりません。",
                "No passwords found in JSON."
            )
            .into());
        }
        out.format = crate::ui!("ログイン JSON", "Login JSON");
        for item in rows {
            let address = ["url", "origin", "hostname", "website"]
                .iter()
                .map(|key| string(item, key))
                .find(|value| !value.is_empty())
                .unwrap_or("");
            let name = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_else(|| string(item, "name"));
            out.add(
                name,
                string(item, "username"),
                string(item, "password"),
                [address],
            )?;
        }
    }
    Ok(out)
}

fn keepass(input: &str) -> Result<Import> {
    let options = roxmltree::ParsingOptions {
        nodes_limit: 250_000,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(input, options).map_err(|_| {
        crate::ui!(
            "XML ファイルの形式が不正か、項目が多すぎます。",
            "Invalid XML or too many items."
        )
    })?;
    let root = doc.root_element();
    if !root.has_tag_name("KeePassFile") {
        return Err(crate::ui!(
            "KeePass 2 の XML エクスポートを選んでください。",
            "Choose a KeePass 2 XML export."
        )
        .into());
    }
    let mut out = Import {
        format: "KeePass XML",
        ..Import::default()
    };
    for entry in root.descendants().filter(|entry| {
        entry.has_tag_name("Entry") && !entry.ancestors().any(|node| node.has_tag_name("History"))
    }) {
        let field = |key| {
            entry
                .children()
                .find_map(|pair| {
                    if !pair.has_tag_name("String")
                        || !pair
                            .children()
                            .any(|node| node.has_tag_name("Key") && node.text() == Some(key))
                    {
                        return None;
                    }
                    let value = pair.children().find(|node| node.has_tag_name("Value"))?;
                    if value
                        .attribute("Protected")
                        .is_some_and(|flag| flag.eq_ignore_ascii_case("true"))
                    {
                        return None;
                    }
                    value.text()
                })
                .unwrap_or("")
        };
        out.add(
            field("Title"),
            field("UserName"),
            field("Password"),
            [field("URL")],
        )?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn browser_csv_accepts_quotes_multiline_utf16_and_extra_columns() {
        let exports = [
            "name,url,username,password,note\r\n\"Name, with comma\",https://example.test/login,user,\"pass,\"\"quote\"\"\nend\",unused\r\n",
            "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\"\r\n\"https://example.test/login\",\"user\",\"pass,\"\"quote\"\"\nend\",,\"https://example.test\"\r\n",
            "Title,URL,Username,Password,Notes,OTPAuth\nName,https://example.test/login,user,\"pass,\"\"quote\"\"\nend\",note,otpauth://ignored\n",
        ];
        for export in exports {
            let mut utf16 = vec![0xff, 0xfe];
            utf16.extend(export.encode_utf16().flat_map(u16::to_le_bytes));
            let parsed = parse(&decode(&utf16).unwrap()).unwrap();
            assert_eq!(parsed.entries.len(), 1);
            assert_eq!(parsed.entries[0].origin, "https://example.test");
            assert_eq!(parsed.entries[0].login, "user");
            assert_eq!(parsed.entries[0].password, "pass,\"quote\"\nend");
        }
        let tsv = parse("\u{feff}サイト\tユーザー名\tパスワード\nhttp://old.example\t\t pass \n")
            .unwrap();
        assert_eq!(tsv.entries[0].origin, "http://old.example");
        assert_eq!(tsv.entries[0].password, " pass ");
        assert!(tsv.entries[0].login.is_empty());
        assert!(parse("url,password\nhttps://example.test,\"unterminated").is_err());
    }

    #[test]
    fn password_manager_exports_read_supported_logins_only() {
        let bitwarden = parse(r#"{"encrypted":false,"items":[
            {"name":"login","login":{"username":"user","password":"bit","uris":[
                {"uri":"https://example.test/page"},{"uri":"https://example.test/again"},{"uri":"https://second.example"}
            ]}},{"name":"Note","type":2}]}"#).unwrap();
        assert_eq!(bitwarden.entries.len(), 2);
        assert_eq!(bitwarden.skipped, 1);
        assert!(parse(r#"{"encrypted":true,"items":[]}"#).is_err());
        assert!(parse(r#"{"logins":[{"encryptedPassword":"opaque"}]}"#).is_err());
        let firefox = parse(
            r#"{"logins":[{"hostname":"https://example.test","username":"user","password":"native"}]}"#,
        )
        .unwrap();
        assert_eq!(firefox.entries[0].password, "native");
        let keepass = parse(
            r#"<KeePassFile><Root><Group><Entry>
            <String><Key>URL</Key><Value>https://example.test</Value></String>
            <String><Key>Password</Key><Value>keepass</Value></String>
            <History><Entry><String><Key>Password</Key><Value>old</Value></String></Entry></History>
            </Entry></Group></Root></KeePassFile>"#,
        )
        .unwrap();
        assert_eq!(keepass.entries.len(), 1);
        assert_eq!(keepass.skipped, 0);
        assert_eq!(keepass.entries[0].password, "keepass");
    }

    #[test]
    fn one_password_archive_imports_only_login_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("export.1pux");
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        archive.start_file("export.data", options).unwrap();
        archive.write_all(br#"{"accounts":[{"vaults":[{"items":[
            {"overview":{"title":"Account","url":"https://example.test","urls":[{"url":"https://example.test/home"}]},
             "details":{"loginFields":[{"designation":"username","value":"id"},{"designation":"password","value":"secret"}]}}
        ]}]}]}"#).unwrap();
        archive.start_file("files/note.txt", options).unwrap();
        archive.write_all(b"attachment").unwrap();
        archive.finish().unwrap();
        let imported = file(&path).unwrap();
        assert_eq!(imported.format, "1Password");
        assert_eq!(imported.entries.len(), 1);
        assert_eq!(imported.entries[0].login, "id");
        assert_eq!(imported.entries[0].password, "secret");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}

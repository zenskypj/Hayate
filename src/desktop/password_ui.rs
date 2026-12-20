//! Hayate dialogs keep the decrypted vault scoped to one visit to the manager.

use std::{
    ffi::{CStr, c_int, c_void},
    ptr,
    time::{Duration, Instant},
};

use zeroize::{Zeroize, Zeroizing};

use super::password_vault::{
    Credential, Item, Result, Unlocked, Vault, https_origin, storage_origin,
};
use super::{
    NativeControl, State, Tab, Widget, callback, connect, ctext,
    gtk::*,
    profile_directory, read_c_string,
    session::{Command, CredentialField},
};

use super::{password_device as device, password_import};

const DEVICE: c_int = 9;
const MANAGE_DEVICE: c_int = 10;
const FILL_BOTH: c_int = 11;
const IMPORT: c_int = 12;
const IMPORT_FILE: c_int = 13;
const IMPORT_PASTE: c_int = 14;
const CLOSE: c_int = -7;
const OK: c_int = -5;
const ADD: c_int = 1;
const EDIT: c_int = 2;
const DELETE: c_int = 3;
const SEARCH: c_int = 4;
const COPY_LOGIN: c_int = 5;
const COPY_PASSWORD: c_int = 6;
const FILL: c_int = 7;
const SAVE_CAPTURE: c_int = 8;
const DRAFT_LIFETIME: Duration = Duration::from_secs(180);

pub(super) struct Draft {
    pub credential: Credential,
    touched: Instant,
}

pub(super) fn remember(tab: &mut Tab, field: CredentialField, value: &str) {
    if field == CredentialField::OtherText {
        return;
    }
    let Some(origin) = https_origin(&tab.committed) else {
        return;
    };
    let now = Instant::now();
    if tab.credential_draft.as_ref().is_none_or(|draft| {
        draft.credential.origin != origin || draft.touched.elapsed() >= DRAFT_LIFETIME
    }) {
        tab.credential_draft = Some(Draft {
            credential: blank(origin),
            touched: now,
        });
    }
    if let Some(draft) = tab.credential_draft.as_mut() {
        draft.touched = now;
        let part = match field {
            CredentialField::Login => &mut draft.credential.login,
            CredentialField::Password => &mut draft.credential.password,
            CredentialField::OtherText => return,
        };
        part.zeroize();
        part.push_str(value);
    }
}

fn blank(origin: String) -> Credential {
    Credential {
        origin,
        name: String::new(),
        login: String::new(),
        password: String::new(),
    }
}

pub(super) fn update_button(state: &mut State) {
    for tab in &mut state.tabs {
        if tab
            .credential_draft
            .as_ref()
            .is_some_and(|draft| draft.touched.elapsed() >= DRAFT_LIFETIME)
        {
            tab.credential_draft = None;
        }
    }
    let ready = state.current().is_some_and(|index| {
        state.tabs[index]
            .credential_draft
            .as_ref()
            .is_some_and(|draft| !draft.credential.password.is_empty())
    });
    // Setting tooltip text queues a display-wide GTK tooltip query. Doing it
    // every frame restarts the hover delay even over unrelated controls.
    if state.password_save_ready == ready {
        return;
    }
    state.password_save_ready = ready;
    unsafe {
        let caption = if ready {
            crate::ui!(
                c"パスワードマネージャー · 入力したパスワードを保存できます",
                c"Password manager · Save the password you entered"
            )
        } else {
            crate::ui!(c"パスワードマネージャー", c"Password manager")
        };
        gtk_widget_set_tooltip_text(state.password_button, caption.as_ptr());
        atk_object_set_name(
            gtk_widget_get_accessible(state.password_button),
            caption.as_ptr(),
        );
        let context = gtk_widget_get_style_context(state.password_button);
        if ready {
            gtk_style_context_add_class(context, c"suggested-action".as_ptr());
        } else {
            gtk_style_context_remove_class(context, c"suggested-action".as_ptr());
        }
    }
}

struct Context {
    tab: u64,
    version: u64,
    origin: String,
    field: Option<CredentialField>,
    has_login: bool,
    draft: Option<Credential>,
}

enum Outcome {
    Closed,
    SavedDraft,
    Fill {
        value: Zeroizing<String>,
        field: CredentialField,
        login: Option<Zeroizing<String>>,
    },
}

pub(super) extern "C" fn open(_button: *mut Widget, data: *mut c_void) {
    let Some(state) = super::CallbackTarget::state(data) else {
        return;
    };
    let Ok(mut browser) = state.try_borrow_mut() else {
        return;
    };
    if !browser.alive || !browser.modules.passwords {
        return;
    }
    browser.dismiss_popovers();
    let window = browser.window;
    let context = browser.current().and_then(|index| {
        let tab = &browser.tabs[index];
        let origin = https_origin(&tab.committed)?;
        let field = tab
            .editor
            .as_ref()
            .and_then(|editor| editor.credential_field);
        let draft = tab
            .credential_draft
            .as_ref()
            .filter(|draft| {
                draft.credential.origin == origin
                    && draft.touched.elapsed() < DRAFT_LIFETIME
                    && !draft.credential.password.is_empty()
            })
            .map(|draft| draft.credential.clone());
        Some(Context {
            tab: tab.id,
            version: tab.version,
            origin,
            field: field.filter(|_| browser.modules.autofill),
            has_login: tab
                .editor
                .as_ref()
                .is_some_and(|editor| editor.credential_has_login),
            draft,
        })
    });
    drop(browser);
    let result = run(window, context.as_ref());
    let Some(context) = context else {
        if let Err(error) = result {
            message(window, &error);
        }
        return;
    };
    match result {
        Ok(Outcome::Closed) => {}
        Ok(Outcome::SavedDraft) => {
            callback(data, |state| {
                if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.id == context.tab)
                    && tab
                        .credential_draft
                        .as_ref()
                        .map(|draft| &draft.credential.password)
                        == context.draft.as_ref().map(|draft| &draft.password)
                {
                    tab.credential_draft = None;
                }
                update_button(state);
                0
            });
        }
        Ok(Outcome::Fill {
            value,
            field,
            login,
        }) => {
            let mut sent = false;
            callback(data, |state| {
                if state.modules.passwords
                    && state.modules.autofill
                    && let Some(index) = state.current()
                {
                    let tab = &mut state.tabs[index];
                    if tab.id == context.tab
                        && tab.version == context.version
                        && https_origin(&tab.committed).as_deref() == Some(&context.origin)
                        && let Some(editor) = tab.editor.as_ref()
                        && matches!(editor.kind, NativeControl::Entry)
                        && editor
                            .credential_field
                            .is_some_and(|candidate| candidate.accepts(field))
                    {
                        sent = tab
                            .commands
                            .send(Command::FillCredential {
                                id: editor.id,
                                version: tab.version,
                                origin: context.origin.clone(),
                                field,
                                value: value.to_string(),
                                login: login.as_deref().cloned(),
                            })
                            .is_ok();
                        if sent {
                            unsafe { gtk_widget_grab_focus(editor.widget) };
                        }
                    }
                }
                0
            });
            if !sent {
                message(
                    window,
                    crate::ui!(
                        "入力先が変わりました。入力欄を選んでやり直してください。",
                        "Input target changed. Select the field and try again."
                    ),
                );
            }
        }
        Err(error) => message(window, &error),
    }
}

fn run(parent: *mut Widget, context: Option<&Context>) -> Result<Outcome> {
    let path = profile_directory()
        .ok_or(crate::ui!(
            "プロファイルフォルダーが見つかりません。",
            "Profile directory not found."
        ))?
        .join("credentials.sqlite3");
    let vault = Vault::open(&path)?;
    let unlocked = loop {
        let initialized = vault.initialized()?;
        let allow_device =
            initialized && vault.device(device::PLATFORM)?.is_some() && device::available(parent);
        let unlock = match prompt_master(parent, initialized, allow_device) {
            Some(Unlock::Password(password)) if initialized => vault.unlock(&password),
            Some(Unlock::Password(password)) => vault.initialize(&password),
            Some(Unlock::Device) => {
                let Some(pin) = prompt_device(parent, false) else {
                    continue;
                };
                let Some(slot) = vault.device(device::PLATFORM)? else {
                    continue;
                };
                device::unlock(parent, &vault, slot, &pin)
            }
            None => return Ok(Outcome::Closed),
        };
        match unlock {
            Ok(unlocked) => break unlocked,
            Err(error) => message(parent, &error),
        }
    };
    manager(parent, &vault, &unlocked, context)
}

enum Unlock {
    Password(Zeroizing<String>),
    Device,
}

fn prompt_master(parent: *mut Widget, initialized: bool, allow_device: bool) -> Option<Unlock> {
    let dialog = Dialog::new(
        parent,
        if initialized {
            crate::ui!(c"保管庫のロックを解除", c"Unlock vault")
        } else {
            crate::ui!(c"マスターパスワードを設定", c"Set master password")
        },
    );
    if !initialized {
        dialog.label(crate::ui!(
            "12文字以上で設定してください。復旧にはマスターパスワードが必要です。",
            "Use at least 12 characters. Recovery requires your master password."
        ));
    }
    let password = dialog.entry(
        crate::ui!(c"マスターパスワード", c"Master password"),
        "",
        true,
    );
    let confirm = (!initialized).then(|| {
        dialog.entry(
            crate::ui!(c"マスターパスワード（確認）", c"Confirm master password"),
            "",
            true,
        )
    });
    dialog.button(crate::ui!(c"キャンセル", c"Cancel"), CLOSE);
    if allow_device {
        dialog.button(
            &ctext(&crate::ui_format!(
                "{} で解除",
                "Unlock with {}",
                device::label()
            )),
            DEVICE,
        );
    }
    dialog.button(
        if initialized {
            crate::ui!(c"解除", c"Unlock")
        } else {
            crate::ui!(c"設定", c"Settings")
        },
        OK,
    );
    dialog.default(OK);
    loop {
        match dialog.run() {
            DEVICE if allow_device => return Some(Unlock::Device),
            OK => {}
            _ => return None,
        }
        let entered = Zeroizing::new(text(password));
        if let Some(confirm) = confirm {
            let again = Zeroizing::new(text(confirm));
            if *entered != *again {
                message(
                    dialog.widget,
                    crate::ui!(
                        "マスターパスワードが一致しません。",
                        "Master passwords do not match."
                    ),
                );
                continue;
            }
        }
        return Some(Unlock::Password(entered));
    }
}

fn manager(
    parent: *mut Widget,
    locked: &Vault,
    vault: &Unlocked<'_>,
    context: Option<&Context>,
) -> Result<Outcome> {
    let dialog = Dialog::new(
        parent,
        crate::ui!(c"パスワードマネージャー", c"Password manager"),
    );
    unsafe {
        gtk_window_set_default_size(
            dialog.widget,
            crate::desktop::dpi::px(700),
            crate::desktop::dpi::px(425),
        )
    };
    let search = dialog.entry(
        crate::ui!(c"サイト・ID・表示名で検索", c"Search by site, ID or name"),
        "",
        false,
    );
    let scroll = unsafe { gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut()) };
    unsafe {
        gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
        gtk_box_pack_start(dialog.content, scroll, 1, 1, 0);
    }
    let list_holder = unsafe { gtk_box_new(BOX_VERTICAL, 0) };
    unsafe { gtk_container_add(scroll, list_holder) };
    let mut list: *mut Widget = ptr::null_mut();
    dialog.button(crate::ui!(c"閉じてロック", c"Close and lock"), CLOSE);
    if device::available(parent) || locked.device(device::PLATFORM)?.is_some() {
        dialog.button(
            crate::ui!(c"端末認証", c"Device authentication"),
            MANAGE_DEVICE,
        );
    }
    if context.and_then(|ctx| ctx.draft.as_ref()).is_some() {
        dialog.button(
            crate::ui!(c"入力したパスワードを保存", c"Save entered password"),
            SAVE_CAPTURE,
        );
    }
    dialog.button(crate::ui!(c"インポート", c"Import"), IMPORT);
    dialog.button(crate::ui!(c"新規追加", c"Add new"), ADD);
    let open_item = dialog.button(crate::ui!(c"選んだ項目を開く", c"Open selected item"), EDIT);
    dialog.button(crate::ui!(c"検索", c"Search"), SEARCH);
    dialog.default(SEARCH);
    loop {
        let mut items = vault.items()?;
        if let Some(context) = context {
            items.sort_by_key(|item| item.credential.origin != context.origin);
        }
        let query = text(search).to_lowercase();
        items.retain(|item| {
            [
                &item.credential.origin,
                &item.credential.login,
                &item.credential.name,
            ]
            .into_iter()
            .any(|value| value.to_lowercase().contains(&query))
        });
        unsafe {
            if !list.is_null() {
                gtk_widget_destroy(list);
            }
            list = gtk_list_box_new();
            gtk_box_pack_start(list_holder, list, 1, 1, 0);
            gtk_widget_set_sensitive(open_item, (!items.is_empty()).into());
            if items.is_empty() {
                let message = if query.is_empty() {
                    crate::ui!(c"保存済みのログイン情報はありません。", c"No saved logins.")
                } else {
                    crate::ui!(
                        c"検索に一致するログイン情報はありません。",
                        c"No matching logins."
                    )
                };
                let label = gtk_label_new(message.as_ptr());
                gtk_widget_set_margin_top(label, 18);
                let row = gtk_list_box_row_new();
                gtk_list_box_row_set_selectable(row, 0);
                gtk_list_box_row_set_activatable(row, 0);
                gtk_container_add(row, label);
                gtk_list_box_insert(list, row, -1);
            }
            for item in &items {
                let credential = &item.credential;
                let name = if credential.name.is_empty() {
                    &credential.origin
                } else {
                    &credential.name
                };
                let login = if credential.login.is_empty() {
                    crate::ui!("ID 未登録", "No ID")
                } else {
                    &credential.login
                };
                let line = if name == &credential.origin {
                    format!("{name}   ·   {login}")
                } else {
                    format!("{name}   ·   {}   ·   {login}", credential.origin)
                };
                let row = gtk_list_box_row_new();
                let label = gtk_label_new(ctext(&line).as_ptr());
                gtk_label_set_xalign(label, 0.0);
                gtk_label_set_line_wrap(label, 1);
                gtk_widget_set_margin_start(label, 8);
                gtk_widget_set_margin_top(label, 6);
                gtk_container_add(row, label);
                gtk_list_box_insert(list, row, -1);
            }
            let list_data = dialog.widget.cast();
            connect(
                list,
                c"row-activated",
                activate_row as *const c_void,
                list_data,
            );
        }
        let selected = match dialog.run() {
            SEARCH => continue,
            MANAGE_DEVICE => {
                if let Err(error) = manage_device(dialog.widget, locked) {
                    message(dialog.widget, &error);
                }
                continue;
            }
            IMPORT => {
                if let Err(error) = import_dialog(&dialog, vault) {
                    message(dialog.widget, &error);
                }
                continue;
            }
            ADD => {
                let original = blank(context.map_or_else(String::new, |ctx| ctx.origin.clone()));
                edit_and_save(&dialog, vault, None, &original);
                continue;
            }
            SAVE_CAPTURE => {
                if let Some(draft) = context.and_then(|ctx| ctx.draft.as_ref())
                    && capture(&dialog, vault, draft)?
                {
                    return Ok(Outcome::SavedDraft);
                }
                continue;
            }
            EDIT => unsafe { gtk_list_box_get_selected_row(list) },
            _ => return Ok(Outcome::Closed),
        };
        if !selected.is_null()
            && let Ok(index) = usize::try_from(unsafe { gtk_list_box_row_get_index(selected) })
            && let Some(item) = items.get(index)
            && let Some(outcome) = item_actions(&dialog, vault, item, context)
        {
            return Ok(outcome);
        }
    }
}

fn import_dialog(parent: &Dialog, vault: &Unlocked<'_>) -> Result<()> {
    let dialog = Dialog::new(
        parent.widget,
        crate::ui!(c"ログイン情報をインポート", c"Import logins"),
    );
    dialog.label(crate::ui!(
        "Chrome・Edge・Firefox・Safari などから書き出した CSV、または TSV を読み込めます。",
        "Import CSV or TSV files from Chrome, Edge, Firefox, Safari and other browsers."
    ));
    dialog.label(crate::ui!("Bitwarden JSON、1Password 1PUX、KeePass 2 XML にも対応しています。表形式や JSON/XML はクリップボードからも取り込めます。", "Also supports Bitwarden JSON, 1Password 1PUX and KeePass 2 XML. Paste tabular text, JSON or XML from the clipboard."));
    dialog.button(crate::ui!(c"キャンセル", c"Cancel"), CLOSE);
    dialog.button(
        crate::ui!(c"クリップボードから", c"From clipboard"),
        IMPORT_PASTE,
    );
    dialog.button(crate::ui!(c"ファイルを選ぶ", c"Choose file"), IMPORT_FILE);
    let imported = match dialog.run() {
        IMPORT_FILE => {
            let path = unsafe {
                let chooser = gtk_file_chooser_native_new(
                    crate::ui!(
                        c"ログインの書き出しファイルを選択",
                        c"Choose a login export"
                    )
                    .as_ptr(),
                    dialog.widget,
                    0,
                    crate::ui!(c"開く", c"Open").as_ptr(),
                    crate::ui!(c"キャンセル", c"Cancel").as_ptr(),
                );
                let path = if gtk_native_dialog_run(chooser) == -3 {
                    super::download_ui::selected_path(chooser)
                        .map(Some)
                        .ok_or(crate::ui!(
                            "ローカルファイルを選んでください。",
                            "Choose a local file."
                        ))
                } else {
                    Ok(None)
                };
                gtk_native_dialog_destroy(chooser);
                g_object_unref(chooser.cast());
                path?
            };
            let Some(path) = path else { return Ok(()) };
            password_import::file(&path)?
        }
        IMPORT_PASTE => {
            let clipboard = read_import_clipboard(dialog.widget)?;
            password_import::parse(&clipboard)?
        }
        _ => return Ok(()),
    };
    drop(dialog);
    let report = vault.preview_import(&imported.entries)?;
    let confirm = Dialog::new(
        parent.widget,
        crate::ui!(c"取り込むログインを確認", c"Review logins to import"),
    );
    confirm.label(&crate::ui_format!("形式: {}\n新規: {} 件\n同一の重複: {} 件\n同じサイト・IDで異なるパスワード: {} 件\n未対応・不完全: {} 件", "Format: {}\nNew: {}\nExact duplicates: {}\nSame site and ID with different passwords: {}\nUnsupported or incomplete: {}",
        imported.format, report.added, report.duplicates, report.conflicts, imported.skipped));
    let conflicts = if report.conflicts > 0 {
        let check = unsafe {
            check_button(crate::ui!(
                c"異なるパスワードも別の項目として追加",
                c"Add different passwords as separate entries"
            ))
        };
        unsafe {
            gtk_box_pack_start(confirm.content, check, 0, 0, 4);
        }
        Some(check)
    } else {
        None
    };
    confirm.label(crate::ui!(
        "保存済みのログイン情報は上書きされません。",
        "Existing logins will not be overwritten."
    ));
    confirm.button(crate::ui!(c"キャンセル", c"Cancel"), CLOSE);
    if report.added > 0 || conflicts.is_some() {
        confirm.button(crate::ui!(c"暗号化して取り込む", c"Encrypt and import"), OK);
    }
    if confirm.run() == OK {
        let keep =
            conflicts.is_some_and(|check| unsafe { gtk_toggle_button_get_active(check) != 0 });
        let applied = vault.import(&imported.entries, keep)?;
        message(
            parent.widget,
            &crate::ui_format!(
                "{} 件のログイン情報を取り込みました。",
                "Imported {} logins.",
                applied.added
            ),
        );
    }
    Ok(())
}

fn read_import_clipboard(window: *mut Widget) -> Result<Zeroizing<String>> {
    unsafe {
        let display = gtk_widget_get_display(window);
        let clipboard = gtk_clipboard_get_for_display(
            display,
            gdk_atom_intern_static_string(c"CLIPBOARD".as_ptr()),
        );
        if clipboard.is_null() {
            return Err(
                crate::ui!("クリップボードを利用できません。", "Clipboard unavailable.").into(),
            );
        }
        let raw = gtk_clipboard_wait_for_text(clipboard);
        if raw.is_null() {
            return Err(crate::ui!(
                "クリップボードに読み込めるテキストがありません。",
                "No readable text on the clipboard."
            )
            .into());
        }
        let text = CStr::from_ptr(raw);
        let len = text.to_bytes().len();
        let result = if len <= password_import::LIMIT {
            text.to_str()
                .map(|value| Zeroizing::new(value.to_owned()))
                .map_err(|_| {
                    crate::ui!(
                        "クリップボードの文字コードを読み取れません。",
                        "Unknown clipboard encoding."
                    )
                })
        } else {
            Err(crate::ui!(
                "クリップボードのテキストは16 MiB以下にしてください。",
                "Clipboard text must be 16 MiB or smaller."
            ))
        };
        std::slice::from_raw_parts_mut(raw.cast::<u8>(), len).zeroize();
        g_free(raw.cast());
        result.map_err(str::to_owned)
    }
}

extern "C" fn activate_row(_list: *mut Widget, _row: *mut Widget, dialog: *mut Widget) {
    unsafe { super::modal::respond(dialog, EDIT) };
}

fn prompt_device(parent: *mut Widget, registering: bool) -> Option<Zeroizing<String>> {
    let dialog = Dialog::new(parent, &ctext(device::label()));
    if device::NEEDS_PIN {
        dialog.label(if registering {
            crate::ui!("FIDO2 キーを1本接続してください。登録と確認で2回、キーへのタッチを求められることがあります。", "Connect one FIDO2 key. You may need to touch it twice to register and verify.")
        } else {
            crate::ui!("登録済みの FIDO2 キーを接続し、認証時にキーにタッチしてください。", "Connect your registered FIDO2 key and touch it when prompted.")
        });
    } else {
        dialog.label(if registering {
            crate::ui!("登録と解除の確認で Windows Hello を2回使用します。両方に成功すると登録が完了します。", "Windows Hello will verify registration and unlocking. Both checks must succeed.")
        } else {
            crate::ui!("Windows Hello で本人確認します。", "Verify your identity with Windows Hello.")
        });
    }
    let pin = device::NEEDS_PIN.then(|| {
        dialog.entry(
            crate::ui!(c"セキュリティキーの PIN", c"Security key PIN"),
            "",
            true,
        )
    });
    dialog.button(crate::ui!(c"キャンセル", c"Cancel"), CLOSE);
    dialog.button(crate::ui!(c"続ける", c"Continue"), OK);
    dialog.default(OK);
    (dialog.run() == OK).then(|| Zeroizing::new(pin.map_or_else(String::new, text)))
}

fn manage_device(parent: *mut Widget, vault: &Vault) -> Result<()> {
    let registered = vault.device(device::PLATFORM)?.is_some();
    let dialog = Dialog::new(parent, crate::ui!(c"端末認証", c"Device authentication"));
    dialog.label(&format!(
        "{} {}",
        device::label(),
        if registered {
            crate::ui!("は登録済みです。", " is registered.")
        } else {
            crate::ui!("を登録します。", " will be registered.")
        }
    ));
    dialog.button(crate::ui!(c"キャンセル", c"Cancel"), CLOSE);
    dialog.button(
        if registered {
            crate::ui!(c"登録を解除", c"Unregister")
        } else {
            crate::ui!(c"登録", c"Register")
        },
        OK,
    );
    if dialog.run() != OK {
        return Ok(());
    }
    drop(dialog);
    let Some(Unlock::Password(password)) = prompt_master(parent, true, false) else {
        return Ok(());
    };
    let unlocked = vault.unlock(&password)?;
    drop(password);
    if registered {
        unlocked.remove_device(device::PLATFORM)?;
    } else if let Some(pin) = prompt_device(parent, true) {
        device::register(parent, &unlocked, &pin)?;
    } else {
        return Ok(());
    }
    message(
        parent,
        if registered {
            crate::ui!(
                "端末認証の登録を解除しました。",
                "Device authentication removed."
            )
        } else {
            crate::ui!(
                "端末認証を登録しました。",
                "Device authentication registered."
            )
        },
    );
    Ok(())
}

fn capture(parent: &Dialog, vault: &Unlocked<'_>, draft: &Credential) -> Result<bool> {
    let existing = vault
        .items()?
        .into_iter()
        .filter(|item| item.credential.origin == draft.origin)
        .collect::<Vec<_>>();
    if existing.is_empty() {
        return Ok(edit_and_save(parent, vault, None, draft));
    }
    let dialog = Dialog::new(
        parent.widget,
        crate::ui!(c"保存先を選ぶ", c"Choose where to save"),
    );
    dialog.label(crate::ui!(
        "既存の項目を更新する場合は、アカウントを選んでください。",
        "Select an account to update an existing login."
    ));
    let list = unsafe { gtk_list_box_new() };
    unsafe { gtk_box_pack_start(dialog.content, list, 1, 1, 0) };
    for item in &existing {
        let login = if item.credential.login.is_empty() {
            crate::ui!("ID 未登録", "No ID")
        } else {
            &item.credential.login
        };
        let label = if item.credential.name.is_empty() {
            login.into()
        } else {
            format!("{}   ·   {login}", item.credential.name)
        };
        unsafe { gtk_list_box_insert(list, gtk_label_new(ctext(&label).as_ptr()), -1) };
    }
    dialog.button(crate::ui!(c"キャンセル", c"Cancel"), CLOSE);
    dialog.button(crate::ui!(c"新規として保存", c"Save as new"), ADD);
    dialog.button(crate::ui!(c"選んだ項目を更新", c"Update selection"), EDIT);
    match dialog.run() {
        ADD => Ok(edit_and_save(parent, vault, None, draft)),
        EDIT => {
            let row = unsafe { gtk_list_box_get_selected_row(list) };
            if row.is_null() {
                return Ok(false);
            }
            let index = unsafe { gtk_list_box_row_get_index(row) };
            let Some(item) = existing.get(index as usize) else {
                return Ok(false);
            };
            let mut updated = item.credential.clone();
            updated.password.zeroize();
            updated.password.push_str(&draft.password);
            if updated.login.is_empty() {
                updated.login.push_str(&draft.login);
            }
            Ok(edit_and_save(parent, vault, Some(item), &updated))
        }
        _ => Ok(false),
    }
}

fn item_actions(
    parent: &Dialog,
    vault: &Unlocked<'_>,
    item: &Item,
    context: Option<&Context>,
) -> Option<Outcome> {
    let credential = &item.credential;
    let dialog = Dialog::new(
        parent.widget,
        crate::ui!(c"保存済みのログイン", c"Saved logins"),
    );
    dialog.label(&credential.origin);
    if !credential.name.is_empty() {
        dialog.label(&credential.name);
    }
    dialog.label(if credential.login.is_empty() {
        crate::ui!("ID 未登録", "No ID")
    } else {
        &credential.login
    });
    dialog.button(crate::ui!(c"戻る", c"Back"), CLOSE);
    dialog.destructive(crate::ui!(c"削除", c"Delete"), DELETE);
    dialog.button(crate::ui!(c"編集・表示", c"View or edit"), EDIT);
    if !credential.login.is_empty() {
        dialog.button(crate::ui!(c"ID をコピー", c"Copy ID"), COPY_LOGIN);
    }
    dialog.button(
        crate::ui!(c"パスワードをコピー", c"Copy password"),
        COPY_PASSWORD,
    );
    let fill = context
        .filter(|ctx| ctx.origin == credential.origin)
        .and_then(|ctx| match ctx.field {
            Some(CredentialField::Password) => {
                Some((CredentialField::Password, &credential.password))
            }
            Some(CredentialField::Login | CredentialField::OtherText)
                if !credential.login.is_empty() =>
            {
                Some((CredentialField::Login, &credential.login))
            }
            _ => None,
        });
    if let Some((field, _)) = fill {
        dialog.button(
            if field == CredentialField::Password {
                crate::ui!(c"パスワードを入力", c"Fill password")
            } else {
                crate::ui!(c"ID を入力", c"Fill ID")
            },
            FILL,
        );
    }
    let can_fill_both = fill.is_some_and(|(field, _)| field == CredentialField::Password)
        && context.is_some_and(|context| context.has_login)
        && !credential.login.is_empty();
    if can_fill_both {
        dialog.button(
            crate::ui!(c"ID とパスワードを入力", c"Fill ID and password"),
            FILL_BOTH,
        );
    }
    match dialog.run() {
        EDIT => {
            edit_and_save(parent, vault, Some(item), credential);
        }
        DELETE => {
            let confirm = Dialog::new(
                parent.widget,
                crate::ui!(c"保存項目を削除", c"Delete saved login"),
            );
            confirm.label(crate::ui!(
                "このログイン情報を保管庫から削除します。",
                "This will remove the login from the vault."
            ));
            confirm.button(crate::ui!(c"キャンセル", c"Cancel"), CLOSE);
            confirm.destructive(crate::ui!(c"削除", c"Delete"), OK);
            if confirm.run() == OK
                && let Err(error) = vault.delete(item)
            {
                message(parent.widget, &error);
            }
        }
        COPY_LOGIN => copy(parent.widget, &credential.login),
        COPY_PASSWORD => copy(parent.widget, &credential.password),
        response @ (FILL | FILL_BOTH) => {
            if let Some((field, value)) = fill {
                return Some(Outcome::Fill {
                    value: Zeroizing::new(value.clone()),
                    field,
                    login: (response == FILL_BOTH && can_fill_both)
                        .then(|| Zeroizing::new(credential.login.clone())),
                });
            }
        }
        _ => {}
    }
    None
}

fn edit_and_save(
    parent: &Dialog,
    vault: &Unlocked<'_>,
    item: Option<&Item>,
    credential: &Credential,
) -> bool {
    let dialog = Dialog::new(
        parent.widget,
        if item.is_some() {
            crate::ui!(c"ログイン情報を編集", c"Edit login")
        } else {
            crate::ui!(c"ログイン情報を保存", c"Save login")
        },
    );
    let site = dialog.entry(
        crate::ui!(c"サイトの URL（HTTP / HTTPS）", c"Site URL (HTTP or HTTPS)"),
        &credential.origin,
        false,
    );
    let name = dialog.entry(
        crate::ui!(c"表示名（任意）", c"Display name (optional)"),
        &credential.name,
        false,
    );
    let login = dialog.entry(
        crate::ui!(c"ログイン ID（任意）", c"Login ID (optional)"),
        &credential.login,
        false,
    );
    let password = dialog.entry(
        crate::ui!(c"パスワード", c"Password"),
        &credential.password,
        true,
    );
    let toggle = unsafe { check_button(crate::ui!(c"パスワードを表示", c"Show password")) };
    unsafe { gtk_box_pack_start(dialog.content, toggle, 0, 0, 0) };
    unsafe {
        connect(
            toggle,
            c"toggled",
            toggle_password as *const c_void,
            password.cast(),
        )
    };
    dialog.button(crate::ui!(c"キャンセル", c"Cancel"), CLOSE);
    dialog.button(crate::ui!(c"保存", c"Save"), OK);
    while dialog.run() == OK {
        let Some(origin) = storage_origin(text(site).trim()) else {
            message(
                dialog.widget,
                crate::ui!(
                    "サイトの HTTP または HTTPS URL を入力してください。",
                    "Enter an HTTP or HTTPS site URL."
                ),
            );
            continue;
        };
        let updated = Credential {
            origin,
            name: text(name),
            login: text(login),
            password: text(password),
        };
        match vault.save(item, &updated) {
            Ok(()) => return true,
            Err(error) => message(dialog.widget, &error),
        }
    }
    false
}

extern "C" fn toggle_password(toggle: *mut Widget, entry: *mut Widget) {
    unsafe { gtk_entry_set_visibility(entry, gtk_toggle_button_get_active(toggle)) };
}

fn copy(widget: *mut Widget, value: &str) {
    unsafe {
        let display = gtk_widget_get_display(widget);
        let clipboard = gtk_clipboard_get_for_display(
            display,
            gdk_atom_intern_static_string(c"CLIPBOARD".as_ptr()),
        );
        if !clipboard.is_null() {
            gtk_clipboard_set_text(clipboard, value.as_ptr().cast(), value.len() as c_int);
        }
    }
}

fn text(entry: *mut Widget) -> String {
    unsafe { read_c_string(gtk_entry_get_text(entry)) }
}

fn message(parent: *mut Widget, message: &str) {
    let dialog = Dialog::new(
        parent,
        crate::ui!(c"パスワードマネージャー", c"Password manager"),
    );
    dialog.label(message);
    dialog.button(crate::ui!(c"閉じる", c"Close"), CLOSE);
    dialog.run();
}

struct Dialog(super::modal::Dialog);

impl std::ops::Deref for Dialog {
    type Target = super::modal::Dialog;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Dialog {
    fn new(parent: *mut Widget, title: &CStr) -> Self {
        let dialog = Self(super::modal::Dialog::new(parent, title));
        unsafe {
            gtk_widget_set_margin_start(dialog.content, 16);
            gtk_widget_set_margin_end(dialog.content, 16);
            gtk_widget_set_margin_top(dialog.content, 12);
            gtk_widget_set_margin_bottom(dialog.content, 12);
        }
        dialog
    }

    fn label(&self, value: &str) -> *mut Widget {
        unsafe {
            let widget = gtk_label_new(ctext(value).as_ptr());
            gtk_label_set_max_width_chars(widget, 48);
            gtk_label_set_xalign(widget, 0.0);
            gtk_label_set_line_wrap(widget, 1);
            gtk_box_pack_start(self.content, widget, 0, 0, 4);
            widget
        }
    }

    fn entry(&self, label: &CStr, value: &str, secret: bool) -> *mut Widget {
        unsafe {
            let widget = gtk_entry_new();
            let caption = self.label(label.to_str().unwrap_or_default());
            gtk_label_set_mnemonic_widget(caption, widget);
            entry_hint(widget, label);
            gtk_entry_set_activates_default(widget, 1);
            if secret {
                gtk_entry_set_visibility(widget, 0);
                gtk_entry_set_input_purpose(widget, 8);
            }
            let mut terminated = Zeroizing::new(value.as_bytes().to_vec());
            terminated.push(0);
            gtk_entry_set_text(widget, terminated.as_ptr().cast());
            gtk_box_pack_start(self.content, widget, 0, 0, 3);
            widget
        }
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe { gtk_widget_destroy(self.widget) };
    }
}

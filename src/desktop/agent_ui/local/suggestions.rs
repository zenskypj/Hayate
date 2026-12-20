//! Generate editable suggestions on demand. No provider, history store or page access.
use super::*;
use std::collections::HashSet;

const ROWS: usize = 7;
pub(in super::super) struct Suggestions {
    toggle: *mut Widget,
    popup: *mut Widget,
    rows: [*mut Widget; ROWS],
    next: *mut Widget,
    choices: Vec<String>,
    offset: usize,
}

fn normalize(text: &str) -> String {
    let mut s = folded(text);
    for (from, to) in [
        ("たぶ", "タブ"),
        ("お気に入り", "ブックマーク"),
        ("ズーム", "倍率"),
        ("文字", "表示"),
        ("大きく", "拡大"),
        ("ひら", "開"),
        ("調べ", "検索"),
        ("探し", "検索"),
        ("要点", "要約"),
        ("まとめ", "要約"),
        ("仕事", "作業"),
    ] {
        s = s.replace(from, to);
    }
    s
}

fn generate(
    local: bool,
    task: bool,
    ctx: &Context,
    draft: &str,
    previous: &str,
    tabs: usize,
) -> Vec<String> {
    let draft = draft.trim();
    let seed = if draft.is_empty() { previous } else { draft };
    let query = normalize(&seed.chars().take(128).collect::<String>());
    let features = grams(&query);
    let mut choices = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |s: &str, bonus: usize| {
        if s == draft || (draft.is_empty() && s == previous) || !seen.insert(s.to_owned()) {
            return;
        }
        let key = normalize(s);
        let terms = grams(&key);
        let common = features.intersection(&terms).count();
        let score = bonus
            + 100 * common / (features.len() + terms.len()).max(1)
            + if !query.is_empty() && key.starts_with(&query) {
                70
            } else if !query.is_empty() && key.contains(&query) {
                40
            } else {
                0
            };
        choices.push((score, s.to_owned()));
    };
    if crate::ui::english() {
        let examples: &[&str] = if local {
            &[
                "Open 3 tabs",
                "Show tabs by site",
                "Select tab 2",
                "Next tab",
                "Open settings",
                "Bookmark this page",
                "Find on page Rust",
                "Restore tab",
                "Zoom in",
                "Summarize: ",
                "/time",
                "/count ",
            ]
        } else if task {
            &[
                "Summarize this page",
                "List open tabs",
                "Show me the page title",
                "Find the main points",
                "Compare these tabs",
                "Read the current page",
                "Show the page URL",
            ]
        } else {
            &[
                "Summarize this text",
                "Explain this in simple terms",
                "Draft an email",
                "Make a checklist",
                "Compare the options",
                "Translate into English",
                "Suggest a title",
                "Plan a trip",
            ]
        };
        for example in examples {
            add(example, 0);
        }
    } else if local {
        if ctx.waiting.is_some() {
            return vec!["キャンセル".into()];
        }
        if draft.is_empty() {
            if !ctx.dialogue.has_topic() {
                for s in ctx.calculator.prompts() {
                    add(s, 210)
                }
            }
            for s in ctx.dialogue.schedule.prompts() {
                add(&s, 200)
            }
            for s in ctx.dialogue.continuations() {
                add(s, 220)
            }
            if ctx.results.len() > 0 && !ctx.dialogue.has_topic() {
                for s in [
                    "その中で固定タブを除いて",
                    "その結果を最近見た順にして",
                    "その中の1件目を表示して",
                    "その結果をブックマークして",
                    "その結果を「調べもの」グループにまとめて",
                ] {
                    add(s, 195)
                }
            }
        }
        if draft.is_empty() && !ctx.dialogue.has_topic() {
            for prompt in ctx.reading.suggestions() {
                add(&prompt, 160);
            }
        }
        if draft.is_empty() {
            for (i, s) in ctx.proposals.iter().enumerate() {
                add(s, 400 - i * 100)
            }
            if ctx.draft.active() && !ctx.dialogue.has_topic() {
                for s in [
                    "もっと短く",
                    "もっと丁寧に",
                    "友達向けに",
                    "元の長さに戻して",
                    "下書きを見せて",
                ] {
                    add(s, 150);
                }
            }
        } else if draft.chars().count() <= 100 {
            for (i, (_, phrase)) in retrieval::rank(draft).into_iter().enumerate() {
                add(phrase, 130 - i * 10)
            }
        }
        if draft.chars().count() >= 20 && draft.chars().count() <= MAX_PROMPT - 3 {
            add(&format!("要約：{draft}"), 100);
        }
        if let Some(prompt) = dialogue::related(&seed.chars().take(128).collect::<String>()) {
            add(prompt, 35)
        }
        for s in ctx.dialogue.prompts() {
            add(
                s,
                if matches!(
                    s,
                    "もっと詳しく"
                        | "別の案は？"
                        | "15分にして"
                        | "あと10分延ばして"
                        | "1時間なら？"
                ) && draft.is_empty()
                {
                    150
                } else {
                    0
                },
            );
        }
        let follow: &[&str] = match ctx.last {
            Some(Find | FindNext | FindPrev) => &["次の検索結果へ", "前の検索結果へ"],
            Some(Zoom | In | Out) => &["今の倍率を教えて", "元の大きさに戻して"],
            Some(Open | List | DuplicateList | Inventory) => &[
                "タブ一覧",
                "サイト別にタブを一覧表示して",
                "同じタブを探して",
            ],
            Some(Down | Up | Bottom) => &["ページの一番上へ", "下に1画面スクロール"],
            _ => &[],
        };
        if draft.is_empty() {
            for s in follow {
                add(s, 90)
            }
        }
        if tabs > 1 {
            add("同じタブを探して", 8);
            add("最近見た3件のタブを見せて", 3);
            add("今のタブ以外の同じサイトのタブを見せて", 3);
            add("休止中のタブを見せて", 1);
            add("固定したタブをまとめてブックマークして", 1);
            add("今のサイトのタブを見せて", 2);
            add("グループ別にタブを見せて", 2);
            if query.contains("重複") || ctx.last == Some(DuplicateList) {
                add("今のタブと固定タブを残して重複を閉じて", 30);
            }
            add("サイト別にタブを一覧表示して", 8);
            for n in 1..=tabs.min(5) {
                add(&format!("{n}番目のタブへ"), 0);
                add(&format!("{n}番目のタブへ移動してからページの一番上へ"), 0);
            }
        }
        for s in [
            "こんにちは",
            "タブ一覧",
            "タブが多すぎて困ってる",
            "倍率を125%にして",
            "今何時？",
            "来週の金曜は何日？",
            "（120＋30）×4は？",
            "励まして",
            "30分で勉強の計画を立てて",
            "90分で英語と数学と読書の予定を組んで",
            "タブバーの位置を変える方法は？",
            "田中さんに「資料の確認」の依頼メールを書いて",
            "文字を大きくしてからページの一番下へ",
        ] {
            add(s, 5)
        }
        for s in [
            "閉じたタブを復元して",
            "新しいウィンドウを開いて",
            "固定タブを見せて",
            "サイト情報を見せて",
            "設定を開いて",
            "ブックマークを開いて",
            "このページをブックマークして",
            "閲覧履歴を開いて",
            "ダウンロードを開いて",
            "このタブを固定して",
            "このタブを複製して",
            "URLをコピー",
            "ページのソースを見せて",
            "ページを印刷",
            "元の大きさに戻して",
            "ページの一番下へ",
            "ページの一番上へ",
            "ページ内検索",
            "検索して",
            "グループに入れて",
            "雑談しよう",
            "疲れた",
            "何ができる？",
            "おはよう",
            "ありがとう",
        ] {
            add(s, 1)
        }
        for n in 1..=4 {
            add(&format!("タブを{n}つ開いて"), 0);
            for dir in ["上", "下"] {
                add(&format!("{dir}に{n}画面スクロール"), 0)
            }
        }
        for z in [80, 90, 100, 110, 125, 150, 175, 200] {
            add(&format!("倍率を{z}%にして"), 0)
        }
        if !draft.is_empty()
            && draft.chars().count() <= 60
            && !draft.contains(['「', '」', '\n', '"', '『', '』'])
        {
            for pattern in [
                "ページ内で「{}」を検索",
                "「{}」を含むタブを探して",
                "右側で「{}」を含むタブを見せて",
                "タイトルに「{}」を含むタブを見せて",
                "ウェブで「{}」を調べて",
            ] {
                add(&pattern.replace("{}", draft), 2);
            }
        }
    } else {
        if draft.chars().count() >= 30 && draft.chars().count() <= MAX_PROMPT {
            let tags = extract::keywords(draft);
            for (term, _) in tags.iter().take(3) {
                for request in [
                    "に関連する箇所を抜き出して",
                    "についての主張と根拠を整理して",
                    "に関する未解決の点を挙げて",
                ] {
                    let proposal = format!("次の文章から「{term}」{request}。\n{draft}");
                    if proposal.chars().count() <= MAX_PROMPT {
                        add(&proposal, 45)
                    }
                }
            }
        }
        if !previous.is_empty() {
            for s in [
                "もう少し具体的な例を挙げて",
                "ここまでの要点を3つにまとめて",
                "別の視点からも考えて",
                "次にやることを整理して",
            ] {
                add(s, 8)
            }
        }
        if task {
            for s in [
                "今開いているページの要点を教えて",
                "このページの専門用語を解説して",
                "ページ内の主張と根拠を整理して",
                "開いているタブの整理方法を提案して",
            ] {
                add(s, 10)
            }
        }
        for s in [
            "今日の作業の優先順位を一緒に考えて",
            "調べものに使う検索語を提案して",
            "集中が続かないときの工夫を教えて",
            "文章を読みやすくするコツは？",
            "勉強の計画を立てたい",
            "気分転換になる話をして",
        ] {
            add(s, 4)
        }
        let topic = if draft.is_empty() {
            "この話題"
        } else {
            draft
        };
        if !draft.is_empty() || !previous.is_empty() {
            for end in [
                "の要点をまとめて",
                "について解説して",
                "のメリットと注意点を比較して",
                "について質問を5つ考えて",
                "の具体例を教えて",
                "について次の一歩を提案して",
            ] {
                for style in ["初心者向けに", "箇条書きで", "短く", "背景も含めて"]
                {
                    let s = format!("{style}「{topic}」{end}");
                    if s.chars().count() <= MAX_PROMPT {
                        add(&s, 0)
                    }
                }
            }
        }
        for subject in [
            "会議の準備",
            "情報収集",
            "プレゼン",
            "読書",
            "語学学習",
            "旅行の計画",
            "メールの下書き",
            "アイデア出し",
        ] {
            for goal in [
                "の進め方を教えて",
                "のチェックリストを作って",
                "でよくある失敗と対策は？",
            ] {
                add(&format!("{subject}{goal}"), 0)
            }
        }
    }
    choices.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    choices.into_iter().map(|(_, s)| s).collect()
}

impl Suggestions {
    pub(in super::super) fn new(composer: *mut Widget) -> Self {
        unsafe {
            let toggle = action_button(crate::ui!(c"候補", c"Suggestions"));
            gtk_widget_set_tooltip_text(
                toggle,
                crate::ui!(
                    c"入力と会話に合わせて端末内で候補を作成",
                    c"Suggest prompts on this device"
                )
                .as_ptr(),
            );
            gtk_widget_set_valign(toggle, ALIGN_CENTER);
            style_class(toggle, c"hayate-agent-mode");
            gtk_box_pack_start(composer, toggle, 0, 0, 0);
            let popup = gtk_popover_new(toggle);
            gtk_popover_set_position(popup, 2);
            let list = gtk_box_new(BOX_VERTICAL, 3);
            gtk_container_add(popup, list);
            let title = gtk_label_new(
                crate::ui!(
                    c"選ぶと入力欄を置き換えます",
                    c"Selecting a suggestion replaces your draft"
                )
                .as_ptr(),
            );
            style_class(title, c"hayate-agent-hint");
            gtk_box_pack_start(list, title, 0, 0, 4);
            let rows = std::array::from_fn(|_| {
                let b = gtk_button_new_with_label(c"".as_ptr());
                let label = gtk_bin_get_child(b);
                gtk_label_set_ellipsize(label, 3);
                gtk_label_set_max_width_chars(label, 28);
                gtk_label_set_xalign(label, 0.);
                gtk_box_pack_start(list, b, 0, 0, 0);
                b
            });
            let next = action_button(crate::ui!(c"次の候補", c"More suggestions"));
            gtk_box_pack_start(list, next, 0, 0, 0);
            gtk_widget_show_all(list);
            Self {
                toggle,
                popup,
                rows,
                next,
                choices: Vec::new(),
                offset: 0,
            }
        }
    }
    pub(in super::super) unsafe fn connect(&self, data: *mut c_void) {
        for w in self.rows.into_iter().chain([self.toggle, self.next]) {
            unsafe { connect(w, c"clicked", choose as *const c_void, data) }
        }
    }
    pub(in super::super) fn reset(&mut self) {
        self.choices.clear();
        self.offset = 0;
        unsafe {
            gtk_popover_popdown(self.popup);
            for b in self.rows {
                gtk_label_set_text(gtk_bin_get_child(b), c"".as_ptr());
                gtk_widget_set_tooltip_text(b, ptr::null());
            }
        }
    }
    fn render(&self) {
        unsafe {
            for (i, b) in self.rows.into_iter().enumerate() {
                let item = self.choices.get(self.offset + i);
                gtk_widget_set_visible(b, item.is_some().into());
                if let Some(s) = item {
                    let label = s.split_whitespace().collect::<Vec<_>>().join(" ");
                    gtk_label_set_text(gtk_bin_get_child(b), ctext(&label).as_ptr());
                    gtk_widget_set_tooltip_text(b, ctext(s).as_ptr());
                }
            }
            gtk_widget_set_visible(self.next, (self.choices.len() > ROWS).into());
            gtk_button_set_label(
                self.next,
                ctext(&format!(
                    "次の候補　{} / {}",
                    1 + self.offset / ROWS,
                    self.choices.len().div_ceil(ROWS)
                ))
                .as_ptr(),
            );
        }
    }
}
extern "C" fn choose(widget: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let sidebar = &mut *state.agent;
        if !sidebar.enabled || sidebar.run.is_some() || sidebar.pending_local.is_some() {
            return 0;
        }
        let menu = &mut sidebar.suggestions;
        if widget == menu.toggle {
            let draft = text_buffer_text(unsafe { gtk_text_view_get_buffer(sidebar.prompt) });
            let previous = sidebar
                .messages
                .iter()
                .rev()
                .find(|m| m.who == "あなた")
                .map_or("", |m| m.text.as_str());
            menu.choices = generate(
                sidebar.local,
                sidebar.task_mode,
                &sidebar.local_context,
                &draft,
                previous,
                state.tabs.len(),
            );
            menu.offset = 0;
            menu.render();
            unsafe { gtk_popover_popup(menu.popup) }
        } else if widget == menu.next {
            menu.offset += ROWS;
            if menu.offset >= menu.choices.len() {
                menu.offset = 0
            }
            menu.render();
        } else if let Some(i) = menu.rows.iter().position(|&b| b == widget)
            && let Some(choice) = menu.choices.get(menu.offset + i).cloned()
        {
            unsafe { gtk_popover_popdown(menu.popup) }
            sidebar.set_prompt(&choice);
            unsafe { gtk_widget_grab_focus(sidebar.prompt) }
        }
        0
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranked_editable_prompts() {
        let mut ctx = Context::default();
        let local = generate(true, false, &ctx, "たぶ", "", 4);
        assert!(local.len() > 70 && local[0].contains("タブ"));
        let mut invalid = Vec::new();
        for s in local {
            if !plan::parse_all(&s, None).is_ok_and(|v| !v.is_empty())
                && ctx.dialogue.reply(&s, 4).is_none()
                && ctx.reading.reply(&s).is_none()
                && ctx.draft.reply(&s).is_none()
                && results::parse(&s).is_none()
                && ctx
                    .calculator
                    .reply(&s, jiff::Zoned::now().date())
                    .is_none()
                && !matches!(s.as_str(), "ページ内検索" | "検索して" | "グループに入れて")
            {
                invalid.push(s);
            }
        }
        assert!(invalid.is_empty(), "{invalid:?}");
        ctx.dialogue.reply("タブが多すぎて困ってる", 4);
        assert_eq!(
            generate(true, false, &ctx, "", "タブが多すぎて困ってる", 4)[0],
            "もっと詳しく"
        );
        assert!(
            !generate(true, false, &ctx, "", "タブが多すぎて困ってる", 4)
                .iter()
                .any(|p| p == "タブが多すぎて困ってる")
        );
        let original =
            "品質管理の手順を見直す。品質管理の担当者は明日決める。品質管理は次回も議論する。";
        let tailored = generate(false, false, &ctx, original, "", 4);
        assert!(
            tailored
                .iter()
                .any(|s| s.contains("「品質管理」") && s.ends_with(original))
        );
        let ai = generate(false, false, &ctx, "Rust GTK", "", 4);
        assert!(ai.len() > 40 && ai[0].contains("Rust GTK"));
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires an isolated GTK display"]
fn gtk_suggestion_rows() {
    unsafe {
        assert_ne!(gtk_init_check(ptr::null_mut(), ptr::null_mut()), 0);
        let window = gtk_window_new(0);
        let composer = gtk_box_new(BOX_HORIZONTAL, 3);
        gtk_container_add(window, composer);
        let mut menu = Suggestions::new(composer);
        gtk_widget_show_all(window);
        menu.choices = generate(true, false, &Context::default(), "タブ", "", 3);
        menu.render();
        gtk_popover_popup(menu.popup);
        assert_eq!(
            read_c_string(gtk_label_get_text(gtk_bin_get_child(menu.rows[0]))),
            menu.choices[0]
        );
        menu.offset = menu.choices.len() - 1;
        menu.render();
        assert_eq!(gtk_widget_get_visible(menu.rows[1]), 0);
        menu.reset();
        assert!(menu.choices.is_empty());
        gtk_widget_destroy(window);
    }
}

//! A conversation-scoped draft. The original slots survive tone and length edits.
//! There is deliberately no address resolution or sending path.
use regex::Regex;
use std::sync::LazyLock;

#[derive(Default, Clone, Copy)]
enum Tone {
    #[default]
    Polite,
    Casual,
    Formal,
}
#[derive(Default)]
pub(super) struct Draft {
    recipient: String,
    subject: String,
    occasion: String,
    tone: Tone,
    short: bool,
    deadline: Option<String>,
}

impl Draft {
    pub(super) fn active(&self) -> bool {
        !self.subject.is_empty()
    }
    pub(super) fn reply(&mut self, input: &str) -> Option<String> {
        static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"^(?:(.{1,24}?)(?:宛てに|宛に|に|へ)[、, ]*)?[「『]([^」』]{1,160})[」』](?:の|についての|について|を)?(依頼|お願い|お礼|感謝|謝罪|お詫び|お断り|断り|催促|リマインド|案内)(?:の)?(?:メール|メッセージ|文|文章|連絡)(?:の下書き)?(?:を)?(?:書いて|考えて|作って|お願い|作成して|下書きして|書いてください)$"
        ).unwrap()
        });
        let text = input.trim_end_matches(['。', '！', '!', '？', '?']);
        if let Some(m) = REQUEST.captures(text) {
            *self = Self {
                recipient: m.get(1).map_or("", |v| v.as_str()).trim().into(),
                subject: m[2].trim().into(),
                occasion: m[3].into(),
                ..Default::default()
            };
        } else if self.active() {
            match text {
                "もっと短く" | "一文で" | "簡潔に" | "短くして" | "短めにして" => {
                    self.short = true
                }
                "もう少し詳しく" | "元の長さに戻して" | "長めにして" => {
                    self.short = false
                }
                "もっと丁寧に" | "より丁寧に" | "かしこまった感じで" | "敬語で" | "丁寧にして" => {
                    self.tone = Tone::Formal
                }
                "もう少し柔らかく"
                | "もっと柔らかく"
                | "カジュアルに"
                | "友達向けに"
                | "くだけた感じで" => self.tone = Tone::Casual,
                "普通の丁寧さで" => self.tone = Tone::Polite,
                "下書きを見せて" | "さっきの文を見せて" => {}
                "下書きを忘れて" | "下書きを破棄して" => {
                    *self = Self::default();
                    return Some(
                        "編集中の下書きを破棄しました。会話欄には以前の文面が残ります。".into(),
                    );
                }
                _ => {
                    let (field, value) = text.split_once(['は', 'を'])?;
                    let value = value
                        .strip_suffix("にして")
                        .unwrap_or(value)
                        .trim()
                        .trim_matches(['「', '」']);
                    if value.is_empty()
                        || value.chars().count() > 80
                        || value.chars().any(char::is_control)
                    {
                        return None;
                    }
                    match field {
                        "宛先" | "相手" => self.recipient = value.into(),
                        "内容" | "件名" => self.subject = value.into(),
                        "期限" | "締め切り" | "締切"
                            if matches!(
                                self.occasion.as_str(),
                                "依頼" | "お願い" | "催促" | "リマインド"
                            ) =>
                        {
                            self.deadline = Some(value.trim_end_matches("まで").into())
                        }
                        _ => return None,
                    }
                }
            }
        } else {
            return None;
        }
        Some(self.render())
    }
    fn render(&self) -> String {
        let subject = &self.subject;
        let deadline = self
            .deadline
            .as_ref()
            .map(|s| format!("{s}までに"))
            .unwrap_or_default();
        let options = match self.occasion.as_str() {
            "お礼" | "感謝" => [
                "ありがとうございました。とても助かりました。",
                "ありがとう！ とても助かったよ。",
                "お力添えをいただき、心より御礼申し上げます。",
            ],
            "謝罪" | "お詫び" => [
                "ご迷惑をおかけして申し訳ありません。",
                "迷惑をかけてごめんね。",
                "ご迷惑をおかけしましたこと、深くお詫び申し上げます。",
            ],
            "お断り" | "断り" => [
                "せっかくのお話ですが、今回は見送らせてください。",
                "声をかけてくれてありがとう。今回は見送るね。",
                "せっかくのお話ではございますが、今回は辞退させていただきたく存じます。",
            ],
            "催促" | "リマインド" => [
                "進み具合を教えていただけますか。",
                "今どんな感じか教えてくれる？",
                "現在のご状況をお知らせいただけますと幸いです。",
            ],
            "案内" => [
                "ご案内します。ご不明な点があればお知らせください。",
                "お知らせだよ。気になることがあれば聞いてね。",
                "ご案内申し上げます。ご不明な点はお気軽にお問い合わせください。",
            ],
            _ => [
                "ご対応をお願いできますか。",
                "お願いできるかな？",
                "ご対応いただけますと幸いです。",
            ],
        };
        let (i, intro, lead) = match self.tone {
            Tone::Polite => (0, "お世話になっております。", "の件で、"),
            Tone::Casual => (1, "お疲れさま！", "のことなんだけど、"),
            Tone::Formal => (
                2,
                "いつも大変お世話になっております。",
                "の件につきまして、",
            ),
        };
        let body = format!("{subject}{lead}{deadline}{}", options[i]);
        if self.short {
            return body;
        }
        let recipient = if self.recipient.is_empty() {
            String::new()
        } else {
            format!("{}\n\n", self.recipient)
        };
        format!(
            "件名　{subject}の{}\n\n{recipient}{intro}\n{body}",
            self.occasion
        )
    }
}

#[test]
fn edits_retain_the_original_parameters() {
    let mut draft = Draft::default();
    assert!(draft.reply("もっと短く").is_none());
    assert!(
        draft
            .reply("田中さんに「見積書の確認」の依頼メールを書いて")
            .unwrap()
            .contains("田中さん")
    );
    draft.reply("期限は金曜日");
    draft.reply("もっと丁寧に");
    let short = draft.reply("もっと短く").unwrap();
    assert!(
        short.contains("金曜日までに")
            && short.contains("見積書の確認")
            && short.contains("幸い")
            && !short.contains("件名")
    );
    assert!(draft.reply("送信して").is_none());
    assert!(
        draft
            .reply("「タブを閉じて」のお礼メールを作って")
            .unwrap()
            .contains("タブを閉じて")
    );
}

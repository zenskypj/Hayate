//! Offline conversation. Responses and retrieved advice never enter the command parser.
use super::*;

#[derive(Default)]
pub(super) struct Dialogue {
    topic: Option<usize>,
    social_topic: Option<&'static str>,
    pub(super) schedule: schedule::Schedule,
    turn: usize,
    detail: usize,
}

struct Advice {
    prompt: &'static str,
    cues: Vec<String>,
    features: std::collections::HashSet<(char, char)>,
    answers: [&'static str; 3],
}
fn advice() -> &'static [Advice] {
    static DATA: OnceLock<Vec<Advice>> = OnceLock::new();
    DATA.get_or_init(|| {
        include_str!("advice.tsv")
            .lines()
            .filter_map(|line| {
                let mut f = line.split('\t');
                let prompt = f.next()?;
                let cues: Vec<_> = f.next()?.split('|').map(folded).collect();
                let mut features = grams(&key(prompt));
                for cue in &cues {
                    features.extend(grams(cue))
                }
                Some(Advice {
                    prompt,
                    cues,
                    features,
                    answers: [f.next()?, f.next()?, f.next()?],
                })
            })
            .collect()
    })
}
fn key(text: &str) -> String {
    folded(text.trim_matches(['。', '！', '!', '？', '?', '〜', '～', '…', '.', 'ー']))
}
fn social() -> &'static std::collections::HashMap<String, [&'static str; 3]> {
    static DATA: OnceLock<std::collections::HashMap<String, [&str; 3]>> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut map = std::collections::HashMap::new();
        for line in include_str!("social.tsv").lines() {
            let mut f = line.split('\t');
            if let (Some(keys), Some(a), Some(b)) = (f.next(), f.next(), f.next()) {
                for k in keys.split('|') {
                    map.insert(key(k), [a, b, keys.split('|').next().unwrap()]);
                }
            }
        }
        map
    })
}

struct Followup {
    topic: &'static str,
    examples: Vec<&'static str>,
    reply: &'static str,
}
fn followups() -> &'static [Followup] {
    static ROWS: OnceLock<Vec<Followup>> = OnceLock::new();
    ROWS.get_or_init(|| {
        include_str!("conversations.tsv")
            .lines()
            .filter_map(|line| {
                let mut f = line.split('\t');
                Some(Followup {
                    topic: f.next()?,
                    examples: f.next()?.split('|').collect(),
                    reply: f.next()?,
                })
            })
            .collect()
    })
}

// Use the same topic model for related prompts and answers. Only reply to a
// partial match when several distinctive pairs agree and one theme stands out.
fn topic(s: &str) -> Option<usize> {
    if s.is_empty() {
        return None;
    }
    let mut direct = None;
    let mut best = 0;
    for (i, a) in advice().iter().enumerate() {
        if key(a.prompt) == s {
            return Some(i);
        }
        let score: usize = a
            .cues
            .iter()
            .filter(|cue| s.contains(cue.as_str()))
            .map(String::len)
            .sum();
        if score > best {
            direct = Some(i);
            best = score;
        }
    }
    if direct.is_some() {
        return direct;
    }
    let terms = grams(s);
    let mut scores = vec![0; advice().len()];
    for term in terms {
        let matches = advice()
            .iter()
            .enumerate()
            .filter(|(_, a)| a.features.contains(&term))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if matches.len() <= 4 {
            for &i in &matches {
                scores[i] += if matches.len() == 1 { 3 } else { 1 };
            }
        }
    }
    let (i, &score) = scores.iter().enumerate().max_by_key(|(_, v)| *v)?;
    (score >= 9
        && scores
            .iter()
            .enumerate()
            .all(|(j, &v)| j == i || score >= v + 4))
    .then_some(i)
}

pub(super) fn related(seed: &str) -> Option<&'static str> {
    topic(&key(seed)).map(|i| advice()[i].prompt)
}

impl Dialogue {
    pub(super) fn has_topic(&self) -> bool {
        self.topic.is_some() || self.schedule.active() || self.social_topic.is_some()
    }
    pub(super) fn continuations(&self) -> impl Iterator<Item = &'static str> {
        followups()
            .iter()
            .filter(|f| Some(f.topic) == self.social_topic)
            .map(|f| f.examples[0])
    }
    pub(super) fn prompts(&self) -> impl Iterator<Item = &'static str> {
        ["もっと詳しく", "別の案は？"]
            .into_iter()
            .filter(|_| self.topic.is_some())
            .chain(
                ["15分にして", "あと10分延ばして", "1時間なら？"]
                    .into_iter()
                    .filter(|_| self.schedule.active()),
            )
            .chain(advice().iter().map(|a| a.prompt))
    }
    // A direct reply to a sidebar question has priority over broader topic
    // matching. Only the very next turn can complete the previous exchange.
    pub(super) fn follow(&mut self, input: &str) -> Option<String> {
        let previous = self.social_topic.take()?;
        let response = key(input);
        let row = followups()
            .iter()
            .find(|f| f.topic == previous && f.examples.iter().any(|s| key(s) == response))?;
        self.social_topic = social().get(&response).map(|answers| answers[2]);
        Some(row.reply.to_owned())
    }
    pub(super) fn reply(&mut self, input: &str, tabs: usize) -> Option<String> {
        if let Some(reply) = self.follow(input) {
            return Some(reply);
        }
        let normalized = ComposingNormalizerBorrowed::new_nfkc().normalize(input);
        if let Some(reply) = self.schedule.reply(&normalized) {
            self.topic = None;
            return Some(reply);
        }
        let s = key(input);
        let s = s
            .strip_prefix("ねえ")
            .or_else(|| s.strip_prefix("hayate"))
            .filter(|v| !v.is_empty())
            .unwrap_or(&s);
        if let Some(i) = self.topic {
            let answer = match s {
                "具体的には"
                | "例えば"
                | "例を教えて"
                | "詳しく"
                | "詳しく教えて"
                | "もっと詳しく教えて"
                | "もう少し詳しく" => 1,
                "別の案は"
                | "他には"
                | "ほかには"
                | "他の方法は"
                | "別の方法は"
                | "別の案も教えて" => 2,
                "もっと詳しく" | "続けて" | "続きは" | "それから" => {
                    1 + self.detail % 2
                }
                _ => 0,
            };
            if answer > 0 {
                self.detail = answer;
                return Some(advice()[i].answers[answer].into());
            }
        }
        let greeting = s.split_once(['。', '!', '?']).filter(|(first, _)| {
            matches!(*first, "こんにちは" | "おはよう" | "こんばんは" | "やあ")
        });
        let s = greeting.map_or(s, |(_, rest)| rest);
        if let Some(answers) = social().get(s).or_else(|| social().get(&key(input))) {
            self.social_topic = Some(answers[2]);
            let answer = answers[self.turn % 2];
            self.turn = self.turn.wrapping_add(1);
            return Some(answer.into());
        }
        if matches!(
            s,
            "アドバイス" | "アドバイスして" | "何かアドバイスして" | "相談したい" | "相談に乗って"
        ) {
            return Some(format!(
                "どんなことに困っていますか？ 今はタブが{tabs}個開いています。タブの整理、調べもの、勉強の進め方など、状況を一言で教えてください。"
            ));
        }
        let i = topic(s)?;
        self.topic = Some(i);
        self.schedule = Default::default();
        self.detail = 0;
        Some(format!(
            "{}\n\n「もっと詳しく」「別の案は？」で続きを聞けます。",
            advice()[i].answers[0]
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn continue_conversation() {
        for row in followups() {
            for s in &row.examples {
                let mut ctx = Context::default();
                assert!(
                    matches!(ctx.respond(row.topic, 1), Response::Answer(_)),
                    "{}",
                    row.topic
                );
                let Response::Answer(answer) = ctx.respond(s, 1) else {
                    panic!("{} / {s}", row.topic)
                };
                assert_eq!(answer, row.reply, "{} / {s}", row.topic);
            }
        }
    }
    #[test]
    fn tailored_plans_and_topics() {
        let mut d = Dialogue::default();
        let answer = d.reply("３０分でRustの勉強をしたい", 2).unwrap();
        assert!(answer.contains("Rustの勉強") && answer.contains("22分"));
        assert!(d.reply("15分にして", 2).unwrap().contains("Rustの勉強"));
        assert!(d.reply("あと10分延ばして", 2).unwrap().contains("25分"));
        assert_eq!(
            related("最近どうも集中力が長く続かない"),
            Some("集中できないときはどうしたらいい")
        );
        assert_eq!(related("まったく別の話です"), None);
        assert!(d.reply("こんにちは！疲れた", 2).is_some());
    }
    #[test]
    fn social_and_advice_are_not_commands() {
        let mut d = Dialogue::default();
        let mut collisions = Vec::new();
        for line in include_str!("social.tsv").lines() {
            let f: Vec<_> = line.split('\t').collect();
            assert_eq!(f.len(), 3);
            for k in f[0].split('|') {
                assert!(d.reply(k, 4).is_some(), "{k}");
                if let Ok(commands) = plan::parse_all(k, None)
                    && !commands.is_empty()
                {
                    collisions.push((k, commands));
                }
            }
        }
        for (i, a) in advice().iter().enumerate() {
            if let Ok(commands) = plan::parse_all(a.prompt, None)
                && !commands.is_empty()
            {
                collisions.push((a.prompt, commands));
            }
            assert!(
                d.reply(a.prompt, 4).unwrap().contains(a.answers[0]),
                "{}",
                a.prompt
            );
            assert_eq!(d.topic, Some(i));
            assert_eq!(d.reply("もっと詳しく", 4).unwrap(), a.answers[1]);
            assert_eq!(d.reply("別の案は？", 4).unwrap(), a.answers[2]);
        }
        assert!(collisions.is_empty(), "{collisions:?}");
    }
}

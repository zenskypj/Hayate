//! Local new-tab page. No remote icons, image URLs or history database access.
use super::{Settings, Theme, appearance_palette, decorative_symbol, escape_markup};
use crate::{
    browser::{HOME, Page, home_url},
    html::NodeId,
    resources::RasterImage,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fmt::Write,
    io::{Cursor, Write as _},
    sync::Arc,
};

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Home {
    wallpaper: String,
    color: String,
    hide_sites: bool,
    photo: String,
}

fn presets() -> &'static [(&'static str, &'static str)] {
    crate::ui!(
        &[
            ("", "自動 · テーマに合わせる"),
            ("white", "単色 · ホワイト"),
            ("mint", "単色 · ミント"),
            ("ink", "単色 · 墨色"),
            ("dawn", "グラデーション · 朝焼け"),
            ("ocean", "グラデーション · 深海"),
            ("coast", "イラスト · 日の出の海岸"),
            ("night", "イラスト · 月明かりの湖"),
            ("color", "好きな色"),
            ("photo", "自分の画像"),
        ],
        &[
            ("", "Auto · Match theme"),
            ("white", "Solid · White"),
            ("mint", "Solid · Mint"),
            ("ink", "Solid · Ink"),
            ("dawn", "Gradient · Dawn"),
            ("ocean", "Gradient · Deep sea"),
            ("coast", "Illustration · Sunrise coast"),
            ("night", "Illustration · Moonlit lake"),
            ("color", "Custom color"),
            ("photo", "Your image"),
        ]
    )
}

fn color(value: &str) -> Option<&str> {
    (value.len() == 7
        && value.starts_with('#')
        && value[1..].bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(value)
}

impl Home {
    fn path() -> Option<std::path::PathBuf> {
        Settings::path().map(|path| path.with_file_name("home.json"))
    }

    fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn background(&self, theme: Theme) -> &str {
        match self.wallpaper.as_str() {
            "white" => "#ffffff",
            "mint" => "#d6f1e6",
            "ink" => "#203345",
            "dawn" => "linear-gradient(135deg,#cfc9fa,#ffdfce)",
            "ocean" => "linear-gradient(135deg,#142652,#118481)",
            "color" => color(&self.color).unwrap_or("#c2e6da"),
            _ if theme == Theme::Dark => "linear-gradient(135deg,#152532,#20463f)",
            _ => "linear-gradient(135deg,#d2f3e7,#dce8fc)",
        }
    }

    fn effective_wallpaper(&self, theme: Theme) -> &str {
        match self.wallpaper.as_str() {
            "" if theme == Theme::Dark => "night",
            "" => "coast",
            wallpaper => wallpaper,
        }
    }

    // Rasterize the adjacent SVGs offline to keep new-tab startup inexpensive.
    fn image(&self, theme: Theme) -> Option<RasterImage> {
        match self.effective_wallpaper(theme) {
            "night" => RasterImage::decode(include_bytes!("night.png")),
            "coast" => RasterImage::decode(include_bytes!("coast.png")),
            "photo" => {
                let bytes = STANDARD.decode(&self.photo).ok()?;
                bytes
                    .starts_with(&[0xff, 0xd8])
                    .then(|| RasterImage::decode(&bytes))?
            }
            _ => None,
        }
    }

    fn encode_photo(bytes: &[u8]) -> Option<String> {
        use image::{ImageFormat, ImageReader};
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        if !matches!(
            reader.format(),
            Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
        ) {
            return None;
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(96 * 1024 * 1024);
        reader.limits(limits);
        let image = reader.decode().ok()?;
        let image = if image.width() > 1920 || image.height() > 1920 {
            image.thumbnail(1920, 1920)
        } else {
            image
        };
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88)
            .encode_image(&image.to_rgb8())
            .ok()?;
        Some(STANDARD.encode(jpeg))
    }

    fn html(&self, settings: &Settings) -> String {
        let palette = appearance_palette(settings);
        let private = crate::desktop::is_private();
        let mut options = String::new();
        for &(key, name) in presets() {
            let selected = if key == self.wallpaper {
                " selected"
            } else {
                ""
            };
            write!(
                options,
                r#"<option value="{key}"{selected}>{name}</option>"#
            )
            .unwrap();
        }
        let sites = if private {
            crate::ui!(
                "<p class=private>プライベートウィンドウ</p>",
                "<p class=private>Private window</p>"
            )
        } else if self.hide_sites {
            ""
        } else {
            crate::ui!(
                r#"<div id="sites" aria-label="よく開くサイト"><p>よく開くサイトがここに表示されます</p></div>"#,
                r#"<div id="sites" aria-label="Frequent sites"><p>Your frequent sites will appear here</p></div>"#
            )
        };
        let customize = if private || !settings.modules.wallpaper || !settings.modules.frequent {
            String::new()
        } else {
            crate::ui_format!(
                r##"<details><summary><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M3 7H8M12 7H21M3 17H13M17 17H21"/><circle cx="10" cy="7" r="2.5"/><circle cx="15" cy="17" r="2.5"/></svg>カスタマイズ</summary>
<form id="customize" action="hayate:home">
<h2>ホームの設定</h2>
<label>壁紙　<select name="wallpaper">{options}</select></label>
<label>好きな色　<input name="color" value="{}" maxlength="7" placeholder="#c2e6da"></label>
<label>画像を使う<input id="photo" name="photo" type="file" accept="image/png,image/jpeg,image/webp"></label>
<p>PNG・JPEG・WebP、8 MB まで。画像を選ぶと壁紙に設定します。</p>
<label><input type="checkbox" name="sites"{}> よく開くサイトを表示</label>
<div class="actions"><button class="primary" type="submit">保存</button><button name="reset" value="1">初期設定に戻す</button></div>
</form></details>"##,
                r##"<details><summary><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M3 7H8M12 7H21M3 17H13M17 17H21"/><circle cx="10" cy="7" r="2.5"/><circle cx="15" cy="17" r="2.5"/></svg>Customize</summary>
<form id="customize" action="hayate:home">
<h2>Home settings</h2>
<label>Wallpaper　<select name="wallpaper">{options}</select></label>
<label>Custom color　<input name="color" value="{}" maxlength="7" placeholder="#c2e6da"></label>
<label>Choose image<input id="photo" name="photo" type="file" accept="image/png,image/jpeg,image/webp"></label>
<p>Choose a PNG, JPEG or WebP image up to 8 MB to set it as your wallpaper.</p>
<label><input type="checkbox" name="sites"{}> Show frequent sites</label>
<div class="actions"><button class="primary" type="submit">Save</button><button name="reset" value="1">Restore defaults</button></div>
</form></details>"##,
                color(&self.color).unwrap_or("#c2e6da"),
                if self.hide_sites { "" } else { " checked" }
            )
        };
        let search = decorative_symbol(include_str!("../../assets/material-symbols/search.svg"));
        let font = settings.ui_font.css(false);
        let engine = settings.search_engine.label();
        let (text, muted, panel, pill, border) = (
            palette.text,
            palette.muted,
            palette.panel,
            palette.pill,
            palette.border,
        );
        let bg = self.background(settings.theme);
        let wallpaper = self.effective_wallpaper(settings.theme);
        let ink = match wallpaper {
            "night" | "ocean" | "ink" | "photo" => "#ffffff",
            "color"
                if color(&self.color).is_some_and(|color| {
                    let rgb = u32::from_str_radix(&color[1..], 16).unwrap();
                    299 * (rgb >> 16) + 587 * ((rgb >> 8) & 255) + 114 * (rgb & 255) < 140000
                }) =>
            {
                "#ffffff"
            }
            _ => "#242965",
        };
        let photo_style = if wallpaper == "photo" {
            "main {background:#102b4366;border-radius:32px;padding:28px} h1,#sites p {text-shadow:0 2px 5px #102632}"
        } else {
            ""
        };
        let arrow = decorative_symbol(include_str!(
            "../../assets/material-symbols/arrow_forward.svg"
        ));
        let gear = decorative_symbol(include_str!("../../assets/material-symbols/settings.svg"));
        let image = if matches!(wallpaper, "coast" | "night" | "photo") {
            r#"<img id="wallpaper" alt="">"#
        } else {
            ""
        };
        let search_form = if settings.modules.home_search {
            crate::ui_format!(
                r#"<form id="search" action="hayate:home" method="get">
{search}<input id="query" name="q" aria-label="検索または URL を入力" placeholder="{engine} で検索、または URL を入力" autofocus>
<button class="primary" type="submit" aria-label="検索" title="検索">{arrow}</button></form>
"#,
                r#"<form id="search" action="hayate:home" method="get">
{search}<input id="query" name="q" aria-label="Search or enter a URL" placeholder="Search {engine} or enter a URL" autofocus>
<button class="primary" type="submit" aria-label="Search" title="Search">{arrow}</button></form>
"#
            )
        } else {
            String::new()
        };
        crate::ui_format!(
            r##"<!doctype html><html lang="ja"><head><meta charset="utf-8"><title>新しいタブ</title>
<style>
html {{color:{text};font-family:{font};background:{panel}}}
body {{margin:0;height:100vh;box-sizing:border-box;background:{bg};display:flex;flex-direction:column;align-items:center;padding:72px 16px 17vh}}
#wallpaper {{position:absolute;top:0;left:0;width:100vw;height:100vh;object-fit:cover;pointer-events:none}}
main {{position:relative;z-index:2;flex-shrink:0;margin:auto 0;width:648px;max-width:100%;box-sizing:border-box}}
h1 {{display:flex;align-items:center;justify-content:center;gap:8px;color:{ink};margin:0 0 32px;font-size:64px;letter-spacing:-3px;line-height:1.2}}
#brand {{width:90px;height:74px}}
#search {{display:flex;align-items:center;gap:14px;border:1px solid {panel};border-radius:34px;padding:7px 8px 7px 22px;background:{panel};box-shadow:0 6px 20px #163a5726;color:{muted}}}
#search:focus-within {{border-color:#7086df}}
input,select,button {{font-family:inherit;color:{text};font-size:15px}}
#query {{flex:1;min-width:0;padding:10px 0;background:transparent;border:0;font-size:17px;outline:none}}
button {{border:0;border-radius:22px;padding:10px 17px;background:{pill};cursor:pointer}}
.primary {{background:#394eaa;color:white}}
.primary:hover {{background:#242965}}
#search button {{display:flex;align-items:center;justify-content:center;width:44px;height:44px;padding:0}}
svg {{display:block;width:22px;height:22px;flex-shrink:0}}
#sites,.actions,header,summary,header a {{display:flex;align-items:center;gap:10px}}
#sites {{margin-top:28px;flex-wrap:wrap;justify-content:center;gap:12px}}
#sites a {{display:flex;flex-direction:column;align-items:center;gap:9px;width:96px;padding:6px 0;border-radius:16px;color:{ink}}}
#sites a:hover {{background:#ffffff50}}
b {{display:flex;align-items:center;justify-content:center;width:48px;height:48px;border:1px solid #ffffff88;border-radius:16px;color:white;font-size:21px;box-shadow:0 3px 9px #17374f29}}
span {{white-space:nowrap;overflow:hidden;text-overflow:ellipsis;box-sizing:border-box;max-width:96px;font-size:13px;font-weight:500;border-radius:10px;background:{panel}dd;color:{text};padding:2px 6px}}
a,summary {{text-decoration:none;color:{text};font-size:14px;cursor:pointer}}
p {{font-size:14px;color:{muted};margin:10px 0}}
#sites p,.private {{color:{ink};font-size:13px;margin:0;text-align:center}} .private {{margin-top:20px}}
header {{position:absolute;z-index:5;top:20px;right:24px;align-items:flex-start}}
summary,header a {{justify-content:center;background:{panel}e8;border-radius:22px;box-shadow:0 2px 8px #14294112;height:40px}}
summary {{padding:0 16px;gap:7px;list-style:none}}
summary svg,header a svg {{width:19px;height:19px}}
header a {{width:40px}}
summary:hover,header a:hover {{background:{panel}}}
#customize {{position:absolute;top:52px;right:0;box-sizing:border-box;width:388px;max-width:92vw;background:{panel};border-radius:22px;box-shadow:0 10px 36px #09243940;padding:22px;display:flex;flex-direction:column;gap:15px;font-size:14px}}
#customize p {{margin:0;font-size:13px}}
#customize h2 {{margin:0;font-size:18px}}
select,input[name=color] {{background:{pill};padding:7px;border-radius:8px;border:1px solid {border};max-width:100%}}
input[name=color] {{width:110px}}
#photo {{width:100%;margin-top:6px}}
.actions {{justify-content:space-between;flex-wrap:wrap}}
@media(max-width:700px) {{h1 {{font-size:46px;gap:8px}} #brand {{width:65px;height:54px}} #sites {{max-width:360px;margin:20px auto 0}} #sites a {{width:28%}} span {{max-width:80px}} #query {{font-size:14px}} #search {{padding-left:14px;gap:6px}} #search button {{width:36px;height:36px}} header {{top:14px;right:14px}}}}
{photo_style}
</style></head><body>{image}<main>
<h1><img id="brand" alt="">Hayate</h1>
{search_form}
{sites}</main><header>{customize}<a href="hayate:settings" aria-label="設定" title="設定">{gear}</a></header></body></html>"##,
            r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>New tab</title>
<style>
html {{color:{text};font-family:{font};background:{panel}}}
body {{margin:0;height:100vh;box-sizing:border-box;background:{bg};display:flex;flex-direction:column;align-items:center;padding:72px 16px 17vh}}
#wallpaper {{position:absolute;top:0;left:0;width:100vw;height:100vh;object-fit:cover;pointer-events:none}}
main {{position:relative;z-index:2;flex-shrink:0;margin:auto 0;width:648px;max-width:100%;box-sizing:border-box}}
h1 {{display:flex;align-items:center;justify-content:center;gap:8px;color:{ink};margin:0 0 32px;font-size:64px;letter-spacing:-3px;line-height:1.2}}
#brand {{width:90px;height:74px}}
#search {{display:flex;align-items:center;gap:14px;border:1px solid {panel};border-radius:34px;padding:7px 8px 7px 22px;background:{panel};box-shadow:0 6px 20px #163a5726;color:{muted}}}
#search:focus-within {{border-color:#7086df}}
input,select,button {{font-family:inherit;color:{text};font-size:15px}}
#query {{flex:1;min-width:0;padding:10px 0;background:transparent;border:0;font-size:17px;outline:none}}
button {{border:0;border-radius:22px;padding:10px 17px;background:{pill};cursor:pointer}}
.primary {{background:#394eaa;color:white}}
.primary:hover {{background:#242965}}
#search button {{display:flex;align-items:center;justify-content:center;width:44px;height:44px;padding:0}}
svg {{display:block;width:22px;height:22px;flex-shrink:0}}
#sites,.actions,header,summary,header a {{display:flex;align-items:center;gap:10px}}
#sites {{margin-top:28px;flex-wrap:wrap;justify-content:center;gap:12px}}
#sites a {{display:flex;flex-direction:column;align-items:center;gap:9px;width:96px;padding:6px 0;border-radius:16px;color:{ink}}}
#sites a:hover {{background:#ffffff50}}
b {{display:flex;align-items:center;justify-content:center;width:48px;height:48px;border:1px solid #ffffff88;border-radius:16px;color:white;font-size:21px;box-shadow:0 3px 9px #17374f29}}
span {{white-space:nowrap;overflow:hidden;text-overflow:ellipsis;box-sizing:border-box;max-width:96px;font-size:13px;font-weight:500;border-radius:10px;background:{panel}dd;color:{text};padding:2px 6px}}
a,summary {{text-decoration:none;color:{text};font-size:14px;cursor:pointer}}
p {{font-size:14px;color:{muted};margin:10px 0}}
#sites p,.private {{color:{ink};font-size:13px;margin:0;text-align:center}} .private {{margin-top:20px}}
header {{position:absolute;z-index:5;top:20px;right:24px;align-items:flex-start}}
summary,header a {{justify-content:center;background:{panel}e8;border-radius:22px;box-shadow:0 2px 8px #14294112;height:40px}}
summary {{padding:0 16px;gap:7px;list-style:none}}
summary svg,header a svg {{width:19px;height:19px}}
header a {{width:40px}}
summary:hover,header a:hover {{background:{panel}}}
#customize {{position:absolute;top:52px;right:0;box-sizing:border-box;width:388px;max-width:92vw;background:{panel};border-radius:22px;box-shadow:0 10px 36px #09243940;padding:22px;display:flex;flex-direction:column;gap:15px;font-size:14px}}
#customize p {{margin:0;font-size:13px}}
#customize h2 {{margin:0;font-size:18px}}
select,input[name=color] {{background:{pill};padding:7px;border-radius:8px;border:1px solid {border};max-width:100%}}
input[name=color] {{width:110px}}
#photo {{width:100%;margin-top:6px}}
.actions {{justify-content:space-between;flex-wrap:wrap}}
@media(max-width:700px) {{h1 {{font-size:46px;gap:8px}} #brand {{width:65px;height:54px}} #sites {{max-width:360px;margin:20px auto 0}} #sites a {{width:28%}} span {{max-width:80px}} #query {{font-size:14px}} #search {{padding-left:14px;gap:6px}} #search button {{width:36px;height:36px}} header {{top:14px;right:14px}}}}
{photo_style}
</style></head><body>{image}<main>
<h1><img id="brand" alt="">Hayate</h1>
{search_form}
{sites}</main><header>{customize}<a href="hayate:settings" aria-label="Settings" title="Settings">{gear}</a></header></body></html>"##
        )
    }
}

/// The desktop icon is composited over navy (36, 41, 101). Every facet of
/// the bird has blue=255, so its blue channel gives the exact edge coverage.
fn brand() -> Option<Arc<RasterImage>> {
    static LOGO: std::sync::OnceLock<Option<Arc<RasterImage>>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| {
        let icon =
            image::load_from_memory(include_bytes!("../../../packaging/hayate-icon.png")).ok()?;
        let crop = icon.crop_imm(28, 46, 200, 164).into_rgb8();
        let mask = image::GrayImage::from_fn(200, 164, |x, y| {
            let blue = u32::from(crop.get_pixel(x, y)[2]);
            let alpha = if blue <= 105 {
                0
            } else {
                (blue - 101) * 255 / 154
            };
            image::Luma([alpha as u8])
        });
        // A soft shadow keeps the white beak visible on light wallpapers.
        let shadow = image::imageops::blur(&mask, 4.0);
        let mut logo = RasterImage::transparent(200, 164)?;
        for (pixel, (x, y, rgb)) in logo.pixels.chunks_exact_mut(4).zip(crop.enumerate_pixels()) {
            let alpha = u32::from(mask.get_pixel(x, y)[0]);
            let shade =
                u32::from(shadow.get_pixel(x, y.saturating_sub(3))[0]) * (255 - alpha) / 765;
            let unmatte = |channel: u8, navy: u32| {
                (u32::from(channel).saturating_sub(navy * (255 - alpha - shade) / 255))
                    .min(alpha + shade)
            };
            let argb = ((alpha + shade) << 24)
                | (unmatte(rgb[0], 36) << 16)
                | (unmatte(rgb[1], 41) << 8)
                | (alpha + 101 * shade / 255);
            pixel.copy_from_slice(&argb.to_ne_bytes());
        }
        Some(Arc::new(logo))
    })
    .clone()
}

impl Page {
    pub(in crate::browser) fn home(preferences: Arc<Settings>) -> Self {
        let mut home = if preferences.modules.wallpaper || preferences.modules.frequent {
            Home::load()
        } else {
            Home::default()
        };
        if !preferences.modules.wallpaper {
            home.wallpaper = if preferences.theme == Theme::Dark {
                "ink"
            } else {
                "white"
            }
            .into();
            home.photo.clear();
        }
        home.hide_sites |= !preferences.modules.frequent;
        let mut page = Self::internal(home_url(), home.html(&preferences));
        if let Some(node) = page.document().element_by_id("brand")
            && let Some(image) = brand()
        {
            page.resources.images.insert(node, image);
        }
        if let Some(node) = page.document().element_by_id("wallpaper")
            && let Some(image) = home.image(preferences.theme)
        {
            page.resources.images.insert(node, Arc::new(image));
        }
        page.preferences = preferences;
        page
    }

    pub(crate) fn customize_home(
        &self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> Option<Result<(), &'static str>> {
        let doc = self.document();
        if self.url.as_str() != HOME
            || crate::desktop::is_private()
            || doc.element_by_id("customize") != Some(form)
        {
            return None;
        }
        let entries = self.forms().entries(doc, form, submitter, "UTF-8");
        let field = |name: &str| {
            entries
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        Some((|| {
            let mut home = Home::default();
            if field("reset").is_none() {
                home.hide_sites = field("sites").is_none();
                home.wallpaper = field("wallpaper").unwrap_or_default().into();
                home.color = field("color").unwrap_or_default().into();
                if let Some(file) = doc
                    .element_by_id("photo")
                    .and_then(|id| self.forms().files(id).first())
                {
                    home.photo = Home::encode_photo(&file.bytes).ok_or(crate::ui!(
                        "画像を読み込めません。別の画像を選択してください。",
                        "Could not load this image. Choose another."
                    ))?;
                    home.wallpaper = "photo".into();
                } else if home.wallpaper == "photo" {
                    home.photo = Home::load().photo;
                    if home.photo.is_empty() {
                        return Err(crate::ui!(
                            "画像ファイルを選択してください。",
                            "Choose an image file."
                        ));
                    }
                } else if home.wallpaper == "color" && color(&home.color).is_none() {
                    return Err(crate::ui!(
                        "色は # と6桁の16進数で指定してください。",
                        "Enter # followed by six hexadecimal digits."
                    ));
                }
            }
            let error = crate::ui!(
                "ホームの設定を保存できません。",
                "Could not save home settings."
            );
            let path = Home::path().ok_or(error)?;
            let directory = path.parent().ok_or(error)?;
            std::fs::create_dir_all(directory).map_err(|_| error)?;
            let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|_| error)?;
            serde_json::to_writer(&mut file, &home).map_err(|_| error)?;
            file.flush().map_err(|_| error)?;
            file.persist(path).map_err(|_| error)?;
            Ok(())
        })())
    }

    pub(crate) fn shows_home_sites(&self) -> bool {
        self.url.as_str() == HOME
            && !crate::desktop::is_private()
            && self.document().element_by_id("sites").is_some()
    }

    pub(crate) fn update_home_sites(&mut self, sites: &[String]) -> bool {
        if !self.shows_home_sites() {
            return false;
        }
        let colors = [
            "#167568", "#4665a0", "#9d5657", "#73559e", "#996022", "#31708a",
        ];
        let mut html = String::new();
        for (site, shade) in sites.iter().zip(colors) {
            let Ok(url) = url::Url::parse(site) else {
                continue;
            };
            if !matches!(url.scheme(), "http" | "https") {
                continue;
            }
            let Some(host) = url.host_str() else { continue };
            let label = escape_markup(host.strip_prefix("www.").unwrap_or(host));
            let origin = escape_markup(&url.origin().ascii_serialization());
            let initial = label.chars().next().unwrap_or('?').to_ascii_uppercase();
            write!(html,r#"<a href="{origin}/" title="{origin}"><b style="background:{shade}">{initial}</b><span>{label}</span></a>"#).unwrap();
        }
        if html.is_empty() {
            html.push_str(crate::ui!(
                "<p>よく開くサイトがここに表示されます</p>",
                "<p>Your frequent sites will appear here</p>"
            ))
        }
        let html = serde_json::to_string(&html).unwrap();
        self.scripts()
            .evaluate(&format!(
                "document.getElementById('sites').innerHTML = {html}"
            ))
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_customization_round_trip() {
        // Isolate all profile writes from other tests and real browser profiles.
        const CHILD: &str = "HAYATE_TEST_HOME_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let temp = tempfile::tempdir().unwrap();
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "browser::internal::home::tests::home_customization_round_trip"
                    ])
                    .env(CHILD, "1")
                    .env_remove("KAZE_PRIVATE")
                    .env("XDG_DATA_HOME", temp.path())
                    .env("LOCALAPPDATA", temp.path())
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        }
        let mut page = Page::home(Arc::default());
        assert!(
            page.document()
                .element_by_id("wallpaper")
                .is_some_and(|id| page.resources.images.contains_key(&id))
        );
        assert!(page.shows_home_sites());
        assert!(page.update_home_sites(&[
            "https://www.example.org/hidden?q=private".into(),
            "file:///abc".into()
        ]));
        let link = || {
            page.document()
                .walk(crate::html::Document::ROOT)
                .filter_map(|(_, node)| node.attribute("href"))
                .find(|href| href.starts_with("https"))
        };
        assert_eq!(link(), Some("https://www.example.org/"));
        let form = page.document().element_by_id("customize").unwrap();
        page.scripts().evaluate("document.querySelector('select').value='color';document.querySelector('[name=color]').value='#2468ab';document.querySelector('[name=sites]').checked=false").unwrap();
        page.customize_home(form, None).unwrap().unwrap();
        assert_eq!(Home::load().background(Theme::Light), "#2468ab");
        assert!(!Page::home(Arc::default()).shows_home_sites());
        page.scripts()
            .evaluate("document.querySelector('[name=color]').value='red'")
            .unwrap();
        assert!(page.customize_home(form, None).unwrap().is_err());
        assert_eq!(Home::load().color, "#2468ab");
        let photo = page.document().element_by_id("photo").unwrap();
        let mut file = crate::html::forms::SelectedFile::empty();
        file.name = "photo.png".into();
        file.bytes = include_bytes!("../../assets/guide-0.png").as_slice().into();
        page.scripts().select_files(photo, vec![file]).unwrap();
        page.customize_home(form, None).unwrap().unwrap();
        assert!(Home::load().image(Theme::Light).is_some());
        let reset = page
            .document()
            .walk(crate::html::Document::ROOT)
            .find(|(_, node)| node.attribute("name") == Some("reset"))
            .unwrap()
            .0;
        page.customize_home(form, Some(reset)).unwrap().unwrap();
        assert!(Home::load().photo.is_empty());
        assert!(Page::home(Arc::default()).shows_home_sites());
    }

    #[test]
    fn home_brand_keeps_icon_facets_and_removes_navy_tile() {
        let logo = brand().unwrap();
        assert_eq!(logo.pixel_width, 200);
        assert_eq!(logo.pixels[..4], [0; 4]);
        for rgb in [
            [119, 166, 255],
            [168, 199, 255],
            [198, 208, 255],
            [243, 247, 255],
            [255, 255, 255],
        ] {
            assert!(
                logo.pixels
                    .chunks_exact(4)
                    .any(|pixel| pixel == crate::resources::argb(rgb[0], rgb[1], rgb[2], 255))
            );
        }
    }

    #[test]
    fn home_rejects_untrusted_wallpaper_input() {
        assert!(Home::encode_photo(b"<svg/>").is_none());
        assert!(color("#000000; background:url(x)").is_none());
        assert!(color("#ff00AA").is_some());
    }
}

#[test]
fn minimal_home_keeps_settings_without_loading_optional_content() {
    let mut prefs = Settings::default();
    prefs.apply_query("preset=minimal");
    let page = Page::home(Arc::new(prefs));
    for id in ["sites", "wallpaper", "search", "customize"] {
        assert!(page.document().element_by_id(id).is_none(), "{id}");
    }
    assert!(page.document().element_by_id("brand").is_some());
}

//! CSS Backgrounds 3. Each longhand keeps its own list. Repetition and
//! truncation to the number of images happen at paint time, never on mutation.
use std::{
    rc::Rc,
    sync::{Arc, LazyLock},
};

use super::{
    Color, Component, ComputedStyle, Length, LinearGradient, PaintImage, PaintSize, Token, Units,
    color_space::{self, FloatColor},
    gradient, ident, non_space,
    paint_image::{self, Repeat},
    serialized,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum BackgroundBox {
    #[default]
    Border,
    Padding,
    Content,
    Text,
}

impl BackgroundBox {
    pub(super) fn parse(value: &Component) -> Option<Self> {
        Some(match ident(value)?.to_ascii_lowercase().as_str() {
            "border-box" => Self::Border,
            "padding-box" => Self::Padding,
            "content-box" => Self::Content,
            "text" => Self::Text,
            _ => return None,
        })
    }

    pub(super) fn as_css(self) -> &'static str {
        match self {
            Self::Border => "border-box",
            Self::Padding => "padding-box",
            Self::Content => "content-box",
            Self::Text => "text",
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Source {
    url: Option<Arc<str>>,
    gradient: Option<LinearGradient>,
}

fn image(
    value: &Component,
    current: Color,
    precise: Option<&FloatColor>,
    units: Units,
) -> Option<Source> {
    if let Some(url) = paint_image::source(value) {
        Some(Source {
            url,
            gradient: None,
        })
    } else {
        let chosen = gradient::image_set(value);
        let value = chosen.as_ref().unwrap_or(value);
        Some(Source {
            url: None,
            gradient: Some(gradient::parse_precise(value, current, precise, units)?),
        })
    }
}

fn attachment(token: &Component) -> Option<&'static str> {
    Some(match ident(token)?.to_ascii_lowercase().as_str() {
        "scroll" => "scroll",
        "local" => "local",
        "fixed" => "fixed",
        _ => return None,
    })
}

#[derive(Clone, Debug, Default)]
pub(super) struct Background {
    images: Vec<Source>,
    sizes: Vec<PaintSize>,
    positions: Vec<[Length; 2]>,
    repeats: Vec<[Repeat; 2]>,
    origins: Vec<BackgroundBox>,
    clips: Vec<BackgroundBox>,
    attachments: Vec<&'static str>,
}

#[derive(Clone, Debug)]
pub(crate) struct Layer {
    pub image: PaintImage,
    pub gradient: Option<LinearGradient>,
    pub origin: BackgroundBox,
    pub clip: BackgroundBox,
    pub fixed: bool,
}

const MAX_LAYERS: usize = 128;

fn layers(input: &[Component]) -> Option<Vec<Vec<&Component>>> {
    let mut result = Vec::new();
    for group in input.split(|v| matches!(v, Component::Token(Token::Comma))) {
        if result.len() >= MAX_LAYERS {
            return None;
        }
        let parts = non_space(group);
        if parts.is_empty() || parts.len() > 16 {
            return None;
        }
        result.push(parts);
    }
    Some(result)
}

fn single<'a>(tokens: &[&'a Component]) -> Option<&'a Component> {
    if let [one] = tokens { Some(*one) } else { None }
}

fn shorthand(
    input: &[Component],
    style: &ComputedStyle,
    units: Units,
) -> Option<(Background, Color, Option<Rc<FloatColor>>)> {
    let current = style.color;
    let layers = layers(input)?;
    let mut background = Background::default();
    let mut base_color = None;
    for (index, layer) in layers.iter().enumerate() {
        let mut source = None;
        let mut repeat = None;
        let mut attach = None;
        let mut origin = None;
        let mut clip = None;
        let mut position = None;
        let mut size = None;
        let mut i = 0;
        while i < layer.len() {
            let item = layer[i];
            i += 1;
            if let Some(value) = image(item, current, style.precise_color.as_deref(), units) {
                if source.replace(value).is_some() {
                    return None;
                }
            } else if let Some(value) =
                color_space::resolve(item, current, style.precise_color.as_deref(), units)
            {
                if index + 1 != layers.len() || base_color.replace(value).is_some() {
                    return None;
                }
            } else if let Some(value) = attachment(item) {
                if attach.replace(value).is_some() {
                    return None;
                }
            } else if let Some(value) = BackgroundBox::parse(item) {
                if clip.is_some() {
                    return None;
                }
                if origin.is_none() && value != BackgroundBox::Text {
                    origin = Some(value);
                } else {
                    clip = Some(value);
                }
            } else if let Some(value) = paint_image::repeat(&[item]) {
                if repeat.is_some() {
                    return None;
                }
                if let Some(both) = layer
                    .get(i)
                    .and_then(|next| paint_image::repeat(&[item, *next]))
                {
                    repeat = Some(both);
                    i += 1;
                } else {
                    repeat = Some(value);
                }
            } else {
                if position.is_some() {
                    return None;
                }
                let start = i - 1;
                let (end, parsed) = (i..=layer.len().min(start + 4)).rev().find_map(|end| {
                    paint_image::position(&layer[start..end], units).map(|point| (end, point))
                })?;
                position = Some(parsed);
                i = end;
                if matches!(layer.get(i), Some(Component::Token(Token::Delim('/')))) {
                    i += 1;
                    let (end, parsed) = (i + 1..=layer.len().min(i + 2)).rev().find_map(|end| {
                        paint_image::dimensions(&layer[i..end], units).map(|parsed| (end, parsed))
                    })?;
                    size = Some(parsed);
                    i = end;
                }
            }
        }
        background.images.push(source.unwrap_or_default());
        background
            .positions
            .push(position.unwrap_or([Length::ZERO; 2]));
        background
            .sizes
            .push(size.unwrap_or(PaintSize::Dimensions([super::Size::Auto; 2])));
        background
            .repeats
            .push(repeat.unwrap_or([Repeat::Repeat; 2]));
        background.attachments.push(attach.unwrap_or("scroll"));
        background
            .origins
            .push(origin.unwrap_or(BackgroundBox::Padding));
        background
            .clips
            .push(clip.or(origin).unwrap_or(BackgroundBox::Border));
    }
    let (paint, precise) = base_color.unwrap_or((Color::TRANSPARENT, None));
    Some((background, paint, precise))
}

fn at<T: Copy>(values: &[T], index: usize, default: T) -> T {
    if values.is_empty() {
        default
    } else {
        values[index % values.len()]
    }
}

impl ComputedStyle {
    fn layers(&self) -> &Background {
        static EMPTY: LazyLock<Background> = LazyLock::new(Background::default);
        self.background_layers.as_deref().unwrap_or(&EMPTY)
    }

    pub(crate) fn background_color_clip(&self) -> BackgroundBox {
        let layers = self.layers();
        at(
            &layers.clips,
            layers.images.len().saturating_sub(1),
            BackgroundBox::Border,
        )
    }

    pub(crate) fn paint_layers(&self) -> impl Iterator<Item = Layer> + '_ {
        let b = self.layers();
        b.images.iter().enumerate().filter_map(|(i, source)| {
            if source.url.is_none() && source.gradient.is_none() {
                return None;
            }
            Some(Layer {
                image: PaintImage {
                    source: source.url.clone(),
                    gradient: None,
                    position: at(&b.positions, i, [Length::ZERO; 2]),
                    size: at(&b.sizes, i, PaintSize::Dimensions([super::Size::Auto; 2])),
                    repeat: at(&b.repeats, i, [Repeat::Repeat; 2]),
                },
                gradient: source.gradient.clone(),
                clip: at(&b.clips, i, BackgroundBox::Border),
                origin: at(&b.origins, i, BackgroundBox::Padding),
                fixed: at(&b.attachments, i, "scroll") == "fixed",
            })
        })
    }

    pub(super) fn background_value(&self, name: &str) -> String {
        let b = self.layers();
        let join = |parts: Vec<String>, default: &str| {
            if parts.is_empty() {
                default.to_owned()
            } else {
                parts.join(", ")
            }
        };
        match name {
            "background-image" => join(
                b.images
                    .iter()
                    .map(|img| {
                        img.gradient.as_ref().map_or_else(
                            || {
                                serialized::image_source(&PaintImage {
                                    source: img.url.clone(),
                                    ..Default::default()
                                })
                            },
                            serialized::gradient,
                        )
                    })
                    .collect(),
                "none",
            ),
            "background-repeat" => join(
                b.repeats
                    .iter()
                    .map(|&repeat| {
                        serialized::image_repeat(&PaintImage {
                            repeat,
                            ..Default::default()
                        })
                    })
                    .collect(),
                "repeat",
            ),
            "background-size" => join(
                b.sizes
                    .iter()
                    .map(|&size| {
                        serialized::image_size(&PaintImage {
                            size,
                            ..Default::default()
                        })
                    })
                    .collect(),
                "auto",
            ),
            "background-position" => join(
                b.positions
                    .iter()
                    .map(|&position| {
                        serialized::image_position(&PaintImage {
                            position,
                            ..Default::default()
                        })
                    })
                    .collect(),
                "0% 0%",
            ),
            "background-attachment" => {
                if b.attachments.is_empty() {
                    "scroll".into()
                } else {
                    b.attachments.join(", ")
                }
            }
            "background-clip" => join(
                b.clips.iter().map(|v| v.as_css().into()).collect(),
                "border-box",
            ),
            "background-origin" => join(
                b.origins.iter().map(|v| v.as_css().into()).collect(),
                "padding-box",
            ),
            _ => String::new(),
        }
    }

    pub(super) fn apply_background(
        &mut self,
        name: &str,
        input: &[Component],
        wide: Option<&Self>,
        units: Units,
    ) -> Option<()> {
        if name == "background" {
            if let Some(style) = wide {
                self.background = style.background;
                self.precise_background = style.precise_background.clone();
                self.background_layers = style.background_layers.clone();
            } else {
                let (parsed, color, precise) = shorthand(input, self, units)?;
                self.precise_background = precise;
                self.background = color;
                self.background_layers = Some(Rc::new(parsed));
            }
        } else {
            macro_rules! list {
                ($field:ident, $parse:expr) => {{
                    let parsed = if let Some(style) = wide {
                        style.layers().$field.clone()
                    } else {
                        layers(input)?
                            .into_iter()
                            .map($parse)
                            .collect::<Option<Vec<_>>>()?
                    };
                    Rc::make_mut(self.background_layers.get_or_insert_with(Rc::default)).$field =
                        parsed;
                }};
            }
            match name {
                "background-image" => {
                    let precise = self.precise_color.clone();
                    let color = self.color;
                    list!(images, |v| image(
                        single(&v)?,
                        color,
                        precise.as_deref(),
                        units
                    ))
                }
                "background-size" => list!(sizes, |v| paint_image::dimensions(&v, units)),
                "background-position" => list!(positions, |v| paint_image::position(&v, units)),
                "background-repeat" => list!(repeats, |v| paint_image::repeat(&v)),
                "background-attachment" => list!(attachments, |v| attachment(single(&v)?)),
                "background-origin" => list!(origins, |v| BackgroundBox::parse(single(&v)?)
                    .filter(|&b| b != BackgroundBox::Text)),
                "background-clip" | "-webkit-background-clip" => {
                    list!(clips, |v| BackgroundBox::parse(single(&v)?))
                }
                _ => return None,
            }
        }
        self.background_clip_text = self.layers().clips.first() == Some(&BackgroundBox::Text);
        self.background_image = self
            .layers()
            .images
            .first()
            .and_then(|i| i.gradient.clone());
        Some(())
    }
}

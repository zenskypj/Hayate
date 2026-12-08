use ureq::http::HeaderMap;
use url::Url;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Policy {
    None,
    NoDowngrade,
    Origin,
    OriginWhenCrossOrigin,
    SameOrigin,
    StrictOrigin,
    #[default]
    StrictOriginWhenCrossOrigin,
    UnsafeUrl,
}

impl Policy {
    pub(super) fn parse(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "no-referrer" => Self::None,
            "no-referrer-when-downgrade" => Self::NoDowngrade,
            "origin" => Self::Origin,
            "origin-when-cross-origin" => Self::OriginWhenCrossOrigin,
            "same-origin" => Self::SameOrigin,
            "strict-origin" => Self::StrictOrigin,
            "strict-origin-when-cross-origin" => Self::StrictOriginWhenCrossOrigin,
            "unsafe-url" => Self::UnsafeUrl,
            _ => return None,
        })
    }

    pub(super) fn from_headers(headers: &HeaderMap) -> Option<Self> {
        headers
            .get_all("referrer-policy")
            .iter()
            .filter_map(|header| header.to_str().ok())
            .flat_map(|header| header.split(','))
            .filter_map(Self::parse)
            .last()
    }

    pub(super) fn header(self, from: &Url, to: &Url) -> Option<String> {
        if !matches!(from.scheme(), "http" | "https") {
            return None;
        }
        let same_origin = from.origin() == to.origin();
        let downgrade = from.scheme() == "https" && to.scheme() != "https";
        let origin_only = match self {
            Self::None => return None,
            Self::SameOrigin if !same_origin => return None,
            Self::NoDowngrade | Self::StrictOrigin | Self::StrictOriginWhenCrossOrigin
                if downgrade =>
            {
                return None;
            }
            Self::Origin | Self::StrictOrigin => true,
            Self::OriginWhenCrossOrigin | Self::StrictOriginWhenCrossOrigin => !same_origin,
            _ => false,
        };
        if origin_only || from.as_str().len() > 4096 {
            return Some(format!("{}/", from.origin().ascii_serialization()));
        }
        let mut sanitized = from.clone();
        sanitized.set_username("").ok()?;
        sanitized.set_password(None).ok()?;
        sanitized.set_fragment(None);
        Some(sanitized.into())
    }
}

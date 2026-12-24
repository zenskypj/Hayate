use crate::html::Node;

/// Capabilities withheld from a framed document. Nested frames inherit them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Restrictions {
    /// Render only: no scripts, storage, input or access from the parent.
    pub inert: bool,
    pub forms: bool,
    pub popups: bool,
    pub top_navigation: bool,
}

impl Restrictions {
    pub(crate) const INERT: Self = Self {
        inert: true,
        forms: true,
        popups: true,
        top_navigation: true,
    };

    pub(crate) fn of(frame: &Node) -> Self {
        frame.attribute("sandbox").map_or(Self::default(), |value| {
            let allows = |token: &str| {
                value
                    .split_ascii_whitespace()
                    .any(|entry| entry.eq_ignore_ascii_case(token))
            };
            // Scripts in an opaque origin are not supported. Such documents
            // stay inert instead of running with their real origin.
            if !allows("allow-scripts") || !allows("allow-same-origin") {
                return Self::INERT;
            }
            Self {
                inert: false,
                forms: !allows("allow-forms"),
                // A new tab cannot inherit these restrictions, so opening one
                // also requires permission to leave the sandbox.
                popups: !allows("allow-popups") || !allows("allow-popups-to-escape-sandbox"),
                // Frames only navigate the top page in response to a click.
                top_navigation: !allows("allow-top-navigation")
                    && !allows("allow-top-navigation-by-user-activation"),
            }
        })
    }

    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            inert: self.inert || other.inert,
            forms: self.forms || other.forms,
            popups: self.popups || other.popups,
            top_navigation: self.top_navigation || other.top_navigation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restrictions(attributes: &str) -> Restrictions {
        let document = crate::html::parse(&format!("<iframe id=frame {attributes}></iframe>"));
        Restrictions::of(document.node(document.element_by_id("frame").unwrap()))
    }

    #[test]
    fn frames_run_only_with_scripts_and_their_own_origin() {
        assert_eq!(restrictions(""), Restrictions::default());
        for value in [
            "",
            "allow-scripts",
            "allow-same-origin",
            "allow-forms allow-popups",
        ] {
            assert_eq!(
                restrictions(&format!("sandbox='{value}'")),
                Restrictions::INERT,
                "{value}"
            );
        }
        assert_eq!(
            restrictions("sandbox=' ALLOW-SCRIPTS\n allow-same-origin '"),
            Restrictions {
                inert: false,
                ..Restrictions::INERT
            }
        );
    }

    #[test]
    fn each_token_lifts_only_its_own_restriction() {
        let with = |tokens: &str| {
            let value = restrictions(&format!(
                "sandbox='allow-scripts allow-same-origin {tokens}'"
            ));
            (value.forms, value.popups, value.top_navigation)
        };
        assert_eq!(with("allow-forms"), (false, true, true));
        assert_eq!(with("allow-popups"), (true, true, true));
        assert_eq!(
            with("allow-popups allow-popups-to-escape-sandbox"),
            (true, false, true)
        );
        assert_eq!(with("allow-top-navigation"), (true, true, false));
        assert_eq!(
            with("allow-top-navigation-by-user-activation"),
            (true, true, false)
        );
        let nested = Restrictions::default().union(restrictions("sandbox"));
        assert_eq!(nested, Restrictions::INERT);
    }
}

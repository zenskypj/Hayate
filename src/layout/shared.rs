//! Pieces of a layout shared between the page on screen and the boxes kept
//! for the next layout. Reading costs nothing extra. Writing copies the
//! piece first if somebody else still holds it.
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

use super::geometry::{BoxPaint, Fragment};

static NO_FRAGMENTS: Vec<Fragment> = Vec::new();

/// The contents of a fragment.
#[derive(Clone, Default)]
pub struct Fragments(Option<Arc<Vec<Fragment>>>);

impl Fragments {
    pub(crate) const fn new() -> Self {
        Self(None)
    }

    /// Hides `Vec::iter_mut`, which would allocate for an empty list.
    pub(crate) fn iter_mut(&mut self) -> std::slice::IterMut<'_, Fragment> {
        match &mut self.0 {
            Some(list) => Arc::make_mut(list).iter_mut(),
            None => [].iter_mut(),
        }
    }

    /// Whether both are the same untouched list.
    #[cfg(test)]
    pub(crate) fn same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl std::fmt::Debug for Fragments {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.deref().fmt(formatter)
    }
}

impl From<Vec<Fragment>> for Fragments {
    fn from(list: Vec<Fragment>) -> Self {
        Self((!list.is_empty()).then(|| Arc::new(list)))
    }
}

impl Deref for Fragments {
    type Target = Vec<Fragment>;

    fn deref(&self) -> &Vec<Fragment> {
        self.0.as_deref().unwrap_or(&NO_FRAGMENTS)
    }
}

impl DerefMut for Fragments {
    fn deref_mut(&mut self) -> &mut Vec<Fragment> {
        Arc::make_mut(self.0.get_or_insert_default())
    }
}

impl<'a> IntoIterator for &'a Fragments {
    type Item = &'a Fragment;
    type IntoIter = std::slice::Iter<'a, Fragment>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Fragments {
    type Item = &'a mut Fragment;
    type IntoIter = std::slice::IterMut<'a, Fragment>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

/// Paint state of a box.
#[derive(Clone, Debug)]
pub struct SharedPaint(Arc<BoxPaint>);

impl From<BoxPaint> for SharedPaint {
    fn from(paint: BoxPaint) -> Self {
        Self(Arc::new(paint))
    }
}

impl AsRef<BoxPaint> for SharedPaint {
    fn as_ref(&self) -> &BoxPaint {
        &self.0
    }
}

impl Deref for SharedPaint {
    type Target = BoxPaint;

    fn deref(&self) -> &BoxPaint {
        &self.0
    }
}

impl DerefMut for SharedPaint {
    fn deref_mut(&mut self) -> &mut BoxPaint {
        Arc::make_mut(&mut self.0)
    }
}

/// Where in a tree of fragments the wanted ones are, so that a change to a
/// few of them leaves all other parts shared. `None` stands for nowhere.
pub(crate) type Trace = Option<Vec<Step>>;

#[derive(Default)]
pub(crate) struct Step {
    pub(crate) wanted: bool,
    pub(crate) inside: Trace,
}

pub(crate) fn trace(fragments: &[Fragment], wanted: &impl Fn(&Fragment) -> bool) -> Trace {
    let mut steps: Trace = None;
    for (index, fragment) in fragments.iter().enumerate() {
        let step = Step {
            wanted: wanted(fragment),
            inside: trace(&fragment.children, wanted),
        };
        if step.wanted || step.inside.is_some() {
            steps.get_or_insert_with(|| fragments.iter().map(|_| Step::default()).collect())
                [index] = step;
        }
    }
    steps
}

/// Calls `edit` for each wanted fragment, containers first, with the origin
/// of its container.
pub(crate) fn edit(
    fragments: &mut [Fragment],
    trace: &Trace,
    [x, y]: [f64; 2],
    edit_one: &mut impl FnMut(&mut Fragment, [f64; 2]),
) {
    let Some(steps) = trace else { return };
    for (fragment, step) in fragments.iter_mut().zip(steps) {
        if step.wanted {
            edit_one(fragment, [x, y]);
        }
        if step.inside.is_some() {
            let origin = [x + fragment.rect.x, y + fragment.rect.y];
            edit(&mut fragment.children, &step.inside, origin, edit_one);
        }
    }
}

/// Finds and changes the wanted fragments.
pub(crate) fn edit_where(
    fragments: &mut [Fragment],
    wanted: impl Fn(&Fragment) -> bool,
    mut edit_one: impl FnMut(&mut Fragment, [f64; 2]),
) {
    let found = trace(fragments, &wanted);
    edit(fragments, &found, [0.; 2], &mut edit_one);
}

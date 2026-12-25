//! `Element.animate` and the `Animation` interface.
//!
//! Rather than reimplementing interpolation, a script animation is registered
//! as a generated `@keyframes` rule plus inline `animation-*` properties, so
//! the existing CSS animation sampler drives it. That covers the properties
//! the sampler understands (`opacity`, `transform`, `width`, `height`), which
//! is what virtually every `element.animate` call animates.

use super::{
    Error, ErrorKind, Native, NodeId, ObjectId, ObjectKind, Realm, RuntimeResult, Value, forms,
};
use crate::html::{Document, InsertPosition, Namespace, NodeKind};
use crate::js::runtime::properties::Attributes;

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Animate,
    GetAnimations,
    Interface,
    Play,
    Pause,
    Cancel,
    Finish,
    Reverse,
    PlayState,
    CurrentTime,
    SetCurrentTime,
    PlaybackRate,
    SetPlaybackRate,
    Effect,
    Finished,
    Ready,
    GetKeyframes(ObjectId),
    GetTiming(ObjectId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::js::runtime) enum PlayState {
    Idle,
    Running,
    Paused,
    Finished,
}

impl PlayState {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Finished => "finished",
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::js::runtime) struct Frame {
    offset: f64,
    declarations: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub(in crate::js::runtime) struct State {
    pub node: NodeId,
    name: String,
    frames: Vec<Frame>,
    pub duration: f64,
    pub delay: f64,
    /// Delay expressed on the page animation clock, so an animation created
    /// after the clock started still begins at progress 0.
    style_delay: f64,
    pub iterations: f64,
    pub direction: String,
    pub fill: String,
    pub play_state: PlayState,
    pub current_time: f64,
    pub playback_rate: f64,
    pub finished: ObjectId,
    pub ready: ObjectId,
    style_node: NodeId,
    previous_style: Option<String>,
}

const APPLIED: [&str; 8] = [
    "animationName",
    "animationDuration",
    "animationDelay",
    "animationIterationCount",
    "animationDirection",
    "animationFillMode",
    "animationTimingFunction",
    "animationPlayState",
];

impl Realm {
    pub(super) fn install_animation(&mut self, target_prototype: ObjectId) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(target_prototype);
        let constructor = self.animation_function("Animation", 0, Method::Interface);
        self.link_constructor(constructor, prototype);
        self.define_global("Animation", constructor);
        for (name, method) in [
            ("play", Method::Play),
            ("pause", Method::Pause),
            ("cancel", Method::Cancel),
            ("finish", Method::Finish),
            ("reverse", Method::Reverse),
        ] {
            let function = self.animation_function(name, 0, method);
            self.install_builtin_method(prototype, name, function);
        }
        for (name, method) in [
            ("playState", Method::PlayState),
            ("currentTime", Method::CurrentTime),
            ("playbackRate", Method::PlaybackRate),
            ("effect", Method::Effect),
            ("finished", Method::Finished),
            ("ready", Method::Ready),
        ] {
            let getter = self.animation_function(&format!("get {name}"), 0, method);
            let mut attributes = Attributes::getter(Value::Object(getter));
            attributes.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), attributes);
        }
        for (name, method) in [
            ("currentTime", Method::SetCurrentTime),
            ("playbackRate", Method::SetPlaybackRate),
        ] {
            let setter = self.animation_function(&format!("set {name}"), 1, method);
            let getter = self.animation_function(
                &format!("get {name}"),
                0,
                match name {
                    "currentTime" => Method::CurrentTime,
                    _ => Method::PlaybackRate,
                },
            );
            self.objects[prototype.0].descriptors.insert(
                name.into(),
                Attributes::accessor(Value::Object(getter), Value::Object(setter)),
            );
        }
        for (name, value) in [("onfinish", Value::Null), ("oncancel", Value::Null)] {
            self.objects[prototype.0]
                .properties
                .insert(name.into(), value);
        }
        let tag = self.symbol_key(crate::js::runtime::symbols::WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("Animation".into()));
        self.objects[prototype.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        self.animation_prototype = Some(prototype);
    }

    fn animation_function(&mut self, name: &str, arity: u8, method: Method) -> ObjectId {
        self.function_builtin(name, arity, Native::Animation(method))
    }

    pub(in crate::js::runtime) fn animation_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Animate => {
                let node = self.node_id(&receiver)?;
                if !matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Element { .. }
                ) {
                    return Err(Error::new(ErrorKind::Type, "animate requires an Element").into());
                }
                let frames = self.parse_keyframes(argument(0))?;
                let (duration, delay, iterations, direction, fill, easing) =
                    self.parse_animation_options(argument(1))?;
                let clock = {
                    let dom = self.dom.as_mut().unwrap();
                    dom.animation_start
                        .get_or_insert_with(std::time::Instant::now)
                        .elapsed()
                        .as_secs_f64()
                        * 1000.0
                };
                let style_delay = delay + clock;
                self.animation_counter = self.animation_counter.wrapping_add(1);
                let name = format!("hayate-anim-{}", self.animation_counter);
                let css = keyframes_css(&name, &frames);
                let style_node = self.insert_generated_style(&css)?;
                let finished = self.host_promise()?;
                let ready = self.host_promise()?;
                self.settle(ready, Value::Undefined, false);
                let state = State {
                    node,
                    name: name.clone(),
                    frames,
                    duration,
                    delay,
                    style_delay,
                    iterations,
                    direction,
                    fill,
                    play_state: PlayState::Running,
                    current_time: 0.0,
                    playback_rate: 1.0,
                    finished,
                    ready,
                    style_node,
                    previous_style: self
                        .dom
                        .as_ref()
                        .unwrap()
                        .document
                        .node(node)
                        .attribute("style")
                        .map(str::to_owned),
                };
                self.apply_animation_style(node, &state, easing);
                let object = self.object(ObjectKind::Animation(Box::new(state)))?;
                if let Some(prototype) = self.animation_prototype {
                    self.objects[object.0].prototype = Some(prototype);
                }
                self.dom.as_mut().unwrap().animations.push(object);
                let total = duration * iterations + delay;
                if total.is_finite() && total > 0.0 {
                    self.schedule_playback(object, total, None)?;
                } else if total.is_finite() {
                    self.finish_animation(object)?;
                }
                Ok(Value::Object(object))
            }
            Method::GetAnimations => {
                let document_node = matches!(&receiver, Value::Object(id)
                    if matches!(self.objects[id.0].kind, ObjectKind::DomNode(node)
                        if matches!(self.dom.as_ref().unwrap().document.node(node).kind, NodeKind::Document)));
                let filter = if document_node {
                    None
                } else {
                    Some(self.node_id(&receiver)?)
                };
                let animations = self
                    .dom
                    .as_ref()
                    .unwrap()
                    .animations
                    .iter()
                    .copied()
                    .filter(|id| match &self.objects[id.0].kind {
                        ObjectKind::Animation(state) => {
                            filter.is_none_or(|node| state.node == node)
                        }
                        _ => false,
                    })
                    .map(Value::Object)
                    .collect::<Vec<_>>();
                self.array_values(animations.into_iter())
            }
            Method::Interface => Err(Error::new(ErrorKind::Type, "Illegal constructor").into()),
            Method::Play | Method::Pause | Method::Cancel | Method::Finish | Method::Reverse => {
                let Value::Object(id) = &receiver else {
                    return Err(Error::new(ErrorKind::Type, "Animation receiver required").into());
                };
                let id = *id;
                self.animation_control(id, method)?;
                Ok(Value::Undefined)
            }
            Method::PlayState
            | Method::CurrentTime
            | Method::PlaybackRate
            | Method::Effect
            | Method::Finished
            | Method::Ready => {
                let Value::Object(id) = &receiver else {
                    return Err(Error::new(ErrorKind::Type, "Animation receiver required").into());
                };
                match method {
                    Method::PlayState => Ok(Value::String(
                        self.animation_state(*id)?.play_state.name().into(),
                    )),
                    Method::CurrentTime => {
                        Ok(Value::Number(self.animation_state(*id)?.current_time))
                    }
                    Method::PlaybackRate => {
                        Ok(Value::Number(self.animation_state(*id)?.playback_rate))
                    }
                    Method::Finished => Ok(Value::Object(self.animation_state(*id)?.finished)),
                    Method::Ready => Ok(Value::Object(self.animation_state(*id)?.ready)),
                    _ => self.animation_effect(*id),
                }
            }
            Method::SetCurrentTime => {
                let Value::Object(id) = &receiver else {
                    return Err(Error::new(ErrorKind::Type, "Animation receiver required").into());
                };
                let time = self.as_number(argument(0))?;
                let id = *id;
                let node = self.animation_state(id)?.node;
                let state = self.animation_state_mut(id)?;
                state.current_time = time.max(0.0);
                self.set_style_property(node, "animationDelay", format!("{}ms", -time.max(0.0)));
                Ok(Value::Undefined)
            }
            Method::SetPlaybackRate => {
                let Value::Object(id) = &receiver else {
                    return Err(Error::new(ErrorKind::Type, "Animation receiver required").into());
                };
                let rate = self.as_number(argument(0))?;
                self.animation_state_mut(*id)?.playback_rate = rate;
                Ok(Value::Undefined)
            }
            Method::GetKeyframes(id) => {
                let frames = self.animation_state(id)?.frames.clone();
                let mut values = Vec::new();
                for frame in frames {
                    let object = self.builtin(ObjectKind::Ordinary);
                    self.objects[object.0]
                        .properties
                        .insert("offset".into(), Value::Number(frame.offset));
                    self.objects[object.0]
                        .properties
                        .insert("easing".into(), Value::String("linear".into()));
                    for (name, value) in frame.declarations {
                        let name = un_kebab(&name);
                        self.objects[object.0]
                            .properties
                            .insert(name.as_str().into(), Value::String(value.as_str().into()));
                    }
                    values.push(Value::Object(object));
                }
                self.array_values(values.into_iter())
            }
            Method::GetTiming(id) => {
                let state = self.animation_state(id)?.clone();
                let timing = self.builtin(ObjectKind::Ordinary);
                for (name, value) in [
                    ("duration", Value::Number(state.duration)),
                    ("delay", Value::Number(state.delay)),
                    ("iterations", Value::Number(state.iterations)),
                    ("direction", Value::String(state.direction.as_str().into())),
                    ("fill", Value::String(state.fill.as_str().into())),
                    (
                        "activeDuration",
                        Value::Number(state.duration * state.iterations),
                    ),
                    (
                        "endTime",
                        Value::Number(state.delay + state.duration * state.iterations),
                    ),
                ] {
                    self.objects[timing.0].properties.insert(name.into(), value);
                }
                Ok(Value::Object(timing))
            }
        }
    }

    pub(in crate::js::runtime) fn run_playback(
        &mut self,
        id: ObjectId,
        event: Option<&'static str>,
    ) -> RuntimeResult<()> {
        if let Some(name) = event {
            self.fire_event(id, name, false, None, &[], true);
        } else if self.animation_state(id)?.play_state == PlayState::Running {
            self.finish_animation(id)?;
        }
        Ok(())
    }

    fn animation_state(&self, id: ObjectId) -> RuntimeResult<&State> {
        match &self.objects[id.0].kind {
            ObjectKind::Animation(state) => Ok(state),
            _ => Err(Error::new(ErrorKind::Type, "Animation receiver required").into()),
        }
    }

    fn animation_state_mut(&mut self, id: ObjectId) -> RuntimeResult<&mut State> {
        match &mut self.objects[id.0].kind {
            ObjectKind::Animation(state) => Ok(state),
            _ => Err(Error::new(ErrorKind::Type, "Animation receiver required").into()),
        }
    }

    fn animation_control(&mut self, id: ObjectId, method: Method) -> RuntimeResult<()> {
        let state = self.animation_state(id)?;
        let node = state.node;
        let fill = state.fill.clone();
        match method {
            Method::Play => {
                self.animation_state_mut(id)?.play_state = PlayState::Running;
                self.set_style_property(node, "animationPlayState", "running".into());
            }
            Method::Pause => {
                self.animation_state_mut(id)?.play_state = PlayState::Paused;
                self.set_style_property(node, "animationPlayState", "paused".into());
            }
            Method::Cancel => {
                if state.play_state == PlayState::Idle {
                    return Ok(());
                }
                // Only undo this effect's longhands. Preserve declarations
                // the author changed while the animation was running.
                let current = self
                    .dom
                    .as_ref()
                    .unwrap()
                    .document
                    .node(node)
                    .attribute("style");
                if let Some(text) = current {
                    let mut declarations = crate::css::cssom::parse(text);
                    if crate::css::cssom::get(&declarations, "animation-name")
                        .is_some_and(|(name, _)| name == state.name)
                    {
                        let original = state.previous_style.as_deref();
                        let before = crate::css::cssom::parse(original.unwrap_or_default());
                        for name in APPLIED.map(kebab) {
                            crate::css::cssom::remove(&mut declarations, &name);
                            if let Some(d) = before.iter().find(|d| d.name == name) {
                                declarations.push(d.clone());
                            }
                        }
                        let attr = if declarations == before {
                            original.map(str::to_owned)
                        } else {
                            Some(crate::css::cssom::serialize(&declarations))
                        };
                        self.set_dom_attribute(node, "style".into(), attr);
                    }
                }
                let style_node = self.animation_state(id)?.style_node;
                self.dom.as_mut().unwrap().document.detach(style_node);
                let finished = self.animation_state(id)?.finished;
                self.animation_state_mut(id)?.play_state = PlayState::Idle;
                let error =
                    self.dom_exception("AbortError".into(), "the animation was cancelled".into())?;
                self.settle(finished, error, true);
                self.queue_playback_event(id, "cancel")?;
            }
            Method::Finish => {
                if !matches!(fill.as_str(), "forwards" | "both") {
                    self.set_style_property(node, "animationFillMode", "forwards".into());
                }
                self.set_style_property(node, "animationDuration", "0ms".into());
                self.set_style_property(node, "animationDelay", "0ms".into());
                self.finish_animation(id)?;
            }
            Method::Reverse => {
                let direction = self.animation_state(id)?.direction.clone();
                let reversed = if direction == "reverse" {
                    "normal"
                } else {
                    "reverse"
                };
                self.set_style_property(node, "animationDirection", reversed.into());
                self.animation_state_mut(id)?.direction = reversed.into();
            }
            _ => {}
        }
        Ok(())
    }

    // Promise reactions run before the playback event, including when a
    // zero-duration animation finishes before the caller installs listeners.
    fn queue_playback_event(&mut self, id: ObjectId, name: &'static str) -> RuntimeResult<()> {
        self.schedule_playback(id, 0.0, Some(name))
    }

    fn finish_animation(&mut self, id: ObjectId) -> RuntimeResult<()> {
        let state = self.animation_state(id)?;
        if state.play_state == PlayState::Finished {
            return Ok(());
        }
        let node = state.node;
        let fill = state.fill.clone();
        let finished = state.finished;
        let frames = state.frames.clone();
        let duration = state.duration;
        let delay = state.delay;
        if let Ok(state) = self.animation_state_mut(id) {
            state.play_state = PlayState::Finished;
            state.current_time = delay + duration;
        }
        // Hold the final frame when the fill mode does.
        if matches!(fill.as_str(), "forwards" | "both") {
            if let Some(frame) = frames
                .iter()
                .max_by(|left, right| left.offset.total_cmp(&right.offset))
            {
                for (name, value) in &frame.declarations {
                    self.set_style_property(node, &un_kebab(name), value.clone());
                }
            }
        }
        self.settle(finished, Value::Object(id), false);
        self.queue_playback_event(id, "finish")
    }

    fn animation_effect(&mut self, id: ObjectId) -> RuntimeResult<Value> {
        let effect = self.builtin(ObjectKind::Ordinary);
        let node = self.animation_state(id)?.node;
        let target = self.dom_wrapper(node)?;
        self.objects[effect.0]
            .properties
            .insert("target".into(), Value::Object(target));
        for (name, method) in [
            ("getKeyframes", Method::GetKeyframes(id)),
            ("getComputedTiming", Method::GetTiming(id)),
        ] {
            let function = self.function_builtin(name, 0, Native::Animation(method));
            self.set_property(effect, name.into(), Value::Object(function))
                .ok();
        }
        Ok(Value::Object(effect))
    }

    fn parse_keyframes(&mut self, value: Value) -> RuntimeResult<Vec<Frame>> {
        let Value::Object(id) = value else {
            return Err(Error::new(ErrorKind::Type, "keyframes must be an object").into());
        };
        let length = self.array_like_length(id)?;
        if length == 0 {
            let frame = self.parse_keyframe(value.clone(), 1.0)?;
            return Ok(vec![frame]);
        }
        self.charge(1 + length as usize)?;
        let mut frames = Vec::new();
        for index in 0..length {
            let item = self.read_property(&value, &index.to_string().as_str().into())?;
            let offset = index as f64 / (length as f64 - 1.0).max(1.0);
            let frame = self.parse_keyframe(item, offset)?;
            frames.push(frame);
        }
        frames.sort_by(|left, right| left.offset.total_cmp(&right.offset));
        Ok(frames)
    }

    fn parse_keyframe(&mut self, value: Value, fallback: f64) -> RuntimeResult<Frame> {
        let Value::Object(id) = value else {
            return Err(Error::new(ErrorKind::Type, "keyframes must be objects").into());
        };
        let mut offset = fallback;
        let mut declarations = Vec::new();
        let keys = self.own_keys(id, true)?;
        for key in keys {
            let Some(name) = key.as_string() else {
                continue;
            };
            let name = name.to_string_lossy();
            let property = self.read_property(&Value::Object(id), &key)?;
            if name == "offset" {
                match &property {
                    Value::Number(number) => offset = number.clamp(0.0, 1.0),
                    Value::String(text) if text.to_string_lossy().ends_with('%') => {
                        if let Ok(number) = text
                            .to_string_lossy()
                            .trim_end_matches('%')
                            .trim()
                            .parse::<f64>()
                        {
                            offset = (number / 100.0).clamp(0.0, 1.0);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if matches!(name.as_str(), "easing" | "composite") {
                continue;
            }
            let text = match &property {
                Value::Number(number) => trim_number(*number),
                other => self.as_string(other.clone())?.to_string_lossy(),
            };
            let property_name = kebab(&name);
            if crate::css::parse_inline_declaration(&property_name, &text).is_none() {
                continue;
            }
            declarations.push((property_name, text));
        }
        Ok(Frame {
            offset,
            declarations,
        })
    }

    fn parse_animation_options(
        &mut self,
        value: Value,
    ) -> RuntimeResult<(f64, f64, f64, String, String, String)> {
        let mut duration = 0.0;
        let mut delay = 0.0;
        let mut iterations = 1.0;
        let mut direction = "normal".to_string();
        let mut fill = "none".to_string();
        let mut easing = "linear".to_string();
        match value {
            Value::Number(number) => duration = number.max(0.0),
            Value::Object(_) => {
                if let Value::Number(number) = self.read_property(&value, &"duration".into())? {
                    duration = number.max(0.0);
                }
                if let Value::Number(number) = self.read_property(&value, &"delay".into())? {
                    delay = number;
                }
                let iterations_value = self.read_property(&value, &"iterations".into())?;
                if let Value::Number(number) = iterations_value {
                    iterations = number.max(0.0);
                } else if let Value::String(text) = iterations_value
                    && text.to_string_lossy() == "Infinity"
                {
                    iterations = f64::INFINITY;
                }
                if let Value::String(text) = self.read_property(&value, &"direction".into())? {
                    let text = text.to_string_lossy();
                    if matches!(
                        text.as_str(),
                        "normal" | "reverse" | "alternate" | "alternate-reverse"
                    ) {
                        direction = text;
                    }
                }
                if let Value::String(text) = self.read_property(&value, &"fill".into())? {
                    let text = text.to_string_lossy();
                    if matches!(text.as_str(), "none" | "forwards" | "backwards" | "both") {
                        fill = text;
                    }
                }
                if let Value::String(text) = self.read_property(&value, &"easing".into())? {
                    let text = text.to_string_lossy();
                    if matches!(
                        text.as_str(),
                        "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out"
                    ) {
                        easing = text;
                    }
                }
            }
            _ => {}
        }
        Ok((duration, delay, iterations, direction, fill, easing))
    }

    // Only called on a Google answer snapshot with repeated components.
    // Each replacement starts the same fade at zero. Sample its visible end
    // on the paint copy without changing JS playback, promises or hit targets.
    pub(super) fn complete_answer_reveals(&self, snapshot: &mut Document) {
        use crate::css::cssom;
        for &id in &self.dom.as_ref().unwrap().animations {
            let ObjectKind::Animation(state) = &self.objects[id.0].kind else {
                continue;
            };
            if !matches!(state.play_state, PlayState::Running | PlayState::Finished)
                || state.duration > 500.0
                || state.iterations != 1.0
                || state.direction != "normal"
                || !matches!(state.frames.as_slice(), [start, end]
                    if start.declarations.iter().any(|(k,v)| k=="opacity" && v=="0")
                    && end.declarations.iter().any(|(k,v)| k=="opacity" && v=="1"))
            {
                continue;
            }
            let node = snapshot.node(state.node);
            if !matches!(node.name(), Some("span" | "mark")) {
                continue;
            }
            let Some(style) = node.attribute("style") else {
                continue;
            };
            let mut answer = false;
            let mut connected = false;
            for parent in std::iter::successors(Some(state.node), |&n| snapshot.dom_parent(n)) {
                let element = snapshot.node(parent);
                if element.attribute("hidden").is_some()
                    || element.attribute("inert").is_some()
                    || element.attribute("aria-hidden") == Some("true")
                {
                    break;
                }
                answer |= element.attribute("data-container-id") == Some("main-col")
                    || element.attribute("data-subtree") == Some("aimc");
                connected = parent == Document::ROOT;
            }
            if !answer || !connected {
                continue;
            }
            let mut props = cssom::parse(style);
            if !matches!(cssom::get(&props,"animation-name"), Some((name,false)) if name==state.name)
                || !matches!(cssom::get(&props,"opacity"),Some((v,false)) if v=="0")
                || !matches!(cssom::get(&props,"pointer-events"),Some((v,_)) if v=="none")
            {
                continue;
            }
            cssom::set(
                &mut props,
                "animation-name",
                "none",
                false,
                snapshot.quirks_mode,
            );
            cssom::set(&mut props, "opacity", "1", false, snapshot.quirks_mode);
            snapshot.set_attribute(state.node, "style".into(), Some(cssom::serialize(&props)));
        }
    }

    fn apply_animation_style(&mut self, node: NodeId, state: &State, easing: String) {
        // Install the generated longhands in one mutation. A streamed answer
        // can start hundreds of short effects within a single callback.
        let mut properties =
            crate::css::cssom::parse(state.previous_style.as_deref().unwrap_or_default());
        let values = [
            state.name.clone(),
            format!("{}ms", state.duration),
            format!("{}ms", state.style_delay),
            if state.iterations.is_finite() {
                trim_number(state.iterations)
            } else {
                "infinite".into()
            },
            state.direction.clone(),
            state.fill.clone(),
            easing,
            "running".into(),
        ];
        let quirks = self.dom.as_ref().unwrap().document.quirks_mode;
        for (name, value) in APPLIED.into_iter().zip(values) {
            crate::css::cssom::set(&mut properties, &kebab(name), &value, false, quirks);
        }
        self.set_dom_attribute(
            node,
            "style".into(),
            Some(crate::css::cssom::serialize(&properties)),
        );
    }

    fn insert_generated_style(&mut self, css: &str) -> RuntimeResult<NodeId> {
        let document = &self.dom.as_ref().unwrap().document;
        let root = document
            .document_element(Document::ROOT)
            .unwrap_or(Document::ROOT);
        let head = document
            .dom_children(root)
            .iter()
            .copied()
            .find(|id| forms::is_html(document.node(*id), "head"))
            .unwrap_or(root);
        let style = self.create_dom_node(
            NodeKind::Element {
                namespace: Namespace::Html,
                name: "style".into(),
                attributes: Vec::new(),
            },
            head,
        )?;
        let _ = self.dom.as_mut().unwrap().document.insert_dom(
            head,
            Some(style),
            InsertPosition::Before(None),
        );
        self.dom
            .as_mut()
            .unwrap()
            .document
            .replace_text(style, css.to_string());
        Ok(style)
    }

    fn set_style_property(&mut self, node: NodeId, property: &str, value: String) {
        let Ok(element) = self.dom_wrapper(node) else {
            return;
        };
        let Ok(style) = self.read_property(&Value::Object(element), &"style".into()) else {
            return;
        };
        if let Value::Object(style) = style {
            // `set_property` writes own properties; CSS declarations go through
            // the assignment hook so the style attribute is rewritten.
            self.assign_property(style, property.into(), Value::String(value.as_str().into()))
                .ok();
        }
    }
}

fn keyframes_css(name: &str, frames: &[Frame]) -> String {
    let mut css = format!("@keyframes {name}{{");
    for frame in frames {
        let offset = (frame.offset * 100.0).clamp(0.0, 100.0);
        css.push_str(&trim_number(offset));
        css.push_str("%{");
        for (property, value) in &frame.declarations {
            css.push_str(property);
            css.push(':');
            css.push_str(value);
            css.push(';');
        }
        css.push('}');
    }
    css.push('}');
    css
}

fn trim_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn kebab(name: &str) -> String {
    if name.starts_with("--") {
        return name.into();
    }
    if name == "cssFloat" {
        return "float".into();
    }
    let mut result = String::new();
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            result.push('-');
            result.push(ch.to_ascii_lowercase());
        } else {
            result.push(ch);
        }
    }
    for prefix in ["webkit-", "moz-", "ms-"] {
        if result.starts_with(prefix) {
            return format!("-{result}");
        }
    }
    result
}

fn un_kebab(name: &str) -> String {
    let mut result = String::new();
    let mut upper = false;
    for ch in name.trim_start_matches('-').chars() {
        if ch == '-' {
            upper = true;
        } else if upper {
            result.push(ch.to_ascii_uppercase());
            upper = false;
        } else {
            result.push(ch);
        }
    }
    result
}

//! WebGL draw/read selection and color attachments. The default framebuffer
//! belongs to the document. Offscreen storage belongs to its GL object, and
//! the context's bindings and attachment references are traced by the JS GC.
mod pixels;

use std::{cell::Cell, rc::Rc, sync::Arc};

use super::{
    Attributes, Context, Error, ErrorKind, FRAMEBUFFER_COMPLETE, INVALID_ENUM, INVALID_OPERATION,
    INVALID_VALUE, Method as Gl, Native, OUT_OF_MEMORY, ObjectId, ObjectKind, RGBA, Realm,
    RuntimeResult, UNSIGNED_BYTE, Value,
};
use crate::{
    js::runtime::{binary::Element, gc::Mark, to_u32},
    resources::{RasterImage, argb},
};

const COLOR_COUNT: usize = 4;
const TEXTURE_UNITS: usize = 32;
const PAGE_ATTACHMENT_PIXELS: u64 = 12_000_000;
const FRAMEBUFFER: u32 = 0x8d40;
const READ_FRAMEBUFFER: u32 = 0x8ca8;
const DRAW_FRAMEBUFFER: u32 = 0x8ca9;
const RENDERBUFFER: u32 = 0x8d41;
const TEXTURE_2D: u32 = 0x0de1;
const TEXTURE0: u32 = 0x84c0;
const COLOR0: u32 = 0x8ce0;
const DRAW0: u32 = 0x8825;
const BACK: u32 = 0x0405;
const NONE: u32 = 0;
const RGBA8: u32 = 0x8058;
const READ_BUFFER: u32 = 0x0c02;
const MAX_DRAW_BUFFERS: u32 = 0x8824;
const MAX_COLOR_ATTACHMENTS: u32 = 0x8cdf;
pub(super) const INVALID_FRAMEBUFFER_OPERATION: u32 = 0x0506;
const INCOMPLETE_ATTACHMENT: u32 = 0x8cd6;
const MISSING_ATTACHMENT: u32 = 0x8cd7;
const INCOMPLETE_DIMENSIONS: u32 = 0x8cd9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::js::runtime) enum Kind {
    Framebuffer,
    Texture,
    Renderbuffer,
}

#[derive(Debug, Clone, Copy)]
pub(in crate::js::runtime) enum Method {
    Create(Kind),
    Bind(Kind),
    Delete(Kind),
    Is(Kind),
    DrawBuffers,
    DrawExtension(ObjectId),
    ReadBuffer,
    Status,
    ActiveTexture,
    TextureImage,
    TextureSubImage,
    TextureStorage,
    RenderbufferStorage,
    ClearBuffer,
    Blit,
    Attach(Kind),
    GetAttachment,
    GetRenderbuffer,
}

#[derive(Clone, Debug)]
pub(in crate::js::runtime) struct State {
    pub(super) draw: Option<ObjectId>,
    pub(super) read: Option<ObjectId>,
    renderbuffer: Option<ObjectId>,
    textures: [Option<ObjectId>; TEXTURE_UNITS],
    unit: usize,
    unpack_alignment: usize,
    flip_y: bool,
    premultiply: bool,
    draw_back: bool,
    read_back: bool,
    extension: Option<ObjectId>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            draw: None,
            read: None,
            renderbuffer: None,
            textures: [None; TEXTURE_UNITS],
            unit: 0,
            unpack_alignment: 4,
            flip_y: false,
            premultiply: false,
            draw_back: true,
            read_back: true,
            extension: None,
        }
    }
}

impl State {
    pub(in crate::js::runtime) fn trace(&self, mark: &mut Mark) {
        for &id in [self.draw, self.read, self.renderbuffer, self.extension]
            .iter()
            .chain(&self.textures)
            .flatten()
        {
            mark.object(id);
        }
    }

    fn target(&self, target: u32, webgl2: bool) -> Result<Option<ObjectId>, u32> {
        match target {
            FRAMEBUFFER => Ok(self.draw),
            DRAW_FRAMEBUFFER if webgl2 => Ok(self.draw),
            READ_FRAMEBUFFER if webgl2 => Ok(self.read),
            _ => Err(INVALID_ENUM),
        }
    }
}

#[derive(Debug)]
pub(in crate::js::runtime) struct Resource {
    owner: ObjectId,
    kind: Kind,
    bound: bool,
    deleted: bool,
    frame: Option<Box<Frame>>,
    image: Option<Arc<RasterImage>>,
    immutable: bool,
    format: u32,
    budget: Rc<Cell<u64>>,
}

impl Resource {
    pub(in crate::js::runtime) fn trace(&self, mark: &mut Mark) {
        mark.object(self.owner);
        if let Some(frame) = &self.frame {
            for id in frame.colors.iter().flatten() {
                mark.object(*id);
            }
        }
    }
    fn pixels(&self) -> u64 {
        self.image.as_ref().map_or(0, |image| image.pixel_count())
    }
}

impl Drop for Resource {
    fn drop(&mut self) {
        self.budget
            .set(self.budget.get().saturating_sub(self.pixels()));
    }
}

#[derive(Debug)]
struct Frame {
    colors: [Option<ObjectId>; COLOR_COUNT],
    draw: [bool; COLOR_COUNT],
    read: Option<usize>,
}

impl Frame {
    fn new() -> Self {
        Self {
            colors: [None; COLOR_COUNT],
            draw: [true, false, false, false],
            read: Some(0),
        }
    }
}

fn number(value: u32) -> Value {
    Value::Number(f64::from(value))
}

fn slot(value: u32) -> Option<usize> {
    value
        .checked_sub(COLOR0)
        .map(|n| n as usize)
        .filter(|&n| n < COLOR_COUNT)
}

pub(in crate::js::runtime) struct Prototypes {
    pub(in crate::js::runtime) objects: [ObjectId; 3],
    budget: Rc<Cell<u64>>,
}

impl Realm {
    fn gl_constant(&mut self, id: ObjectId, name: &str, value: u32) {
        self.objects[id.0]
            .properties
            .insert(name.into(), number(value));
        self.objects[id.0]
            .descriptors
            .insert(name.into(), Attributes::data(false, false, false));
    }

    fn gl_buffer_constants(&mut self, target: ObjectId, suffix: &str) {
        for (name, value) in [
            ("MAX_DRAW_BUFFERS", MAX_DRAW_BUFFERS),
            ("MAX_COLOR_ATTACHMENTS", MAX_COLOR_ATTACHMENTS),
        ] {
            self.gl_constant(target, &format!("{name}{suffix}"), value);
        }
        for n in 0..16 {
            self.gl_constant(target, &format!("DRAW_BUFFER{n}{suffix}"), DRAW0 + n);
            self.gl_constant(target, &format!("COLOR_ATTACHMENT{n}{suffix}"), COLOR0 + n);
        }
    }

    pub(super) fn install_gl_targets(&mut self, webgl: ObjectId, webgl2: ObjectId) -> Prototypes {
        let objects = ["WebGLFramebuffer", "WebGLTexture", "WebGLRenderbuffer"].map(|name| {
            let prototype = self.builtin(ObjectKind::Ordinary);
            let constructor = self.function_builtin(name, 0, Native::WebGl(Gl::Interface));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
            self.symbol_property(
                prototype,
                self.symbol_key(super::super::symbols::WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
            prototype
        });
        use Kind::*;
        for (name, length, method) in [
            ("createFramebuffer", 0, Method::Create(Framebuffer)),
            ("createTexture", 0, Method::Create(Texture)),
            ("createRenderbuffer", 0, Method::Create(Renderbuffer)),
            ("bindFramebuffer", 2, Method::Bind(Framebuffer)),
            ("bindTexture", 2, Method::Bind(Texture)),
            ("bindRenderbuffer", 2, Method::Bind(Renderbuffer)),
            ("deleteFramebuffer", 1, Method::Delete(Framebuffer)),
            ("deleteTexture", 1, Method::Delete(Texture)),
            ("deleteRenderbuffer", 1, Method::Delete(Renderbuffer)),
            ("isFramebuffer", 1, Method::Is(Framebuffer)),
            ("isTexture", 1, Method::Is(Texture)),
            ("isRenderbuffer", 1, Method::Is(Renderbuffer)),
            ("framebufferTexture2D", 5, Method::Attach(Texture)),
            ("framebufferRenderbuffer", 4, Method::Attach(Renderbuffer)),
            ("checkFramebufferStatus", 1, Method::Status),
            ("activeTexture", 1, Method::ActiveTexture),
            ("texImage2D", 9, Method::TextureImage),
            ("texSubImage2D", 9, Method::TextureSubImage),
            ("renderbufferStorage", 4, Method::RenderbufferStorage),
            (
                "getFramebufferAttachmentParameter",
                3,
                Method::GetAttachment,
            ),
            ("getRenderbufferParameter", 2, Method::GetRenderbuffer),
        ] {
            let function = self.function_builtin(name, length, Native::WebGl(Gl::Target(method)));
            self.install_builtin_method(webgl, name, function);
            self.install_builtin_method(webgl2, name, function);
        }
        for (name, length, method) in [
            ("drawBuffers", 1, Method::DrawBuffers),
            ("readBuffer", 1, Method::ReadBuffer),
            ("texStorage2D", 5, Method::TextureStorage),
            ("clearBufferfv", 3, Method::ClearBuffer),
            ("blitFramebuffer", 10, Method::Blit),
        ] {
            let function = self.function_builtin(name, length, Native::WebGl(Gl::Target(method)));
            self.install_builtin_method(webgl2, name, function);
        }
        for (name, value) in [
            ("DRAW_FRAMEBUFFER", DRAW_FRAMEBUFFER),
            ("READ_FRAMEBUFFER", READ_FRAMEBUFFER),
            ("DRAW_FRAMEBUFFER_BINDING", 0x8ca6),
            ("READ_FRAMEBUFFER_BINDING", 0x8caa),
            ("READ_BUFFER", READ_BUFFER),
            ("RGBA8", RGBA8),
        ] {
            self.gl_constant(webgl2, name, value);
        }
        self.gl_buffer_constants(webgl2, "");
        self.gl_constant(webgl2, "COLOR", 0x1800);
        for n in 1..TEXTURE_UNITS as u32 {
            self.gl_constant(webgl, &format!("TEXTURE{n}"), TEXTURE0 + n);
        }
        Prototypes {
            objects,
            budget: Rc::default(),
        }
    }

    pub(super) fn gl_draw_extension(&mut self, context: ObjectId) -> RuntimeResult<Value> {
        if self.webgl_state_mut(context).webgl2 {
            return Ok(Value::Null);
        }
        if let Some(id) = self.webgl_state_mut(context).targets.extension {
            return Ok(Value::Object(id));
        }
        let id = self.object(ObjectKind::Ordinary)?;
        self.gl_buffer_constants(id, "_WEBGL");
        let method = self.function_builtin(
            "drawBuffersWEBGL",
            1,
            Native::WebGl(Gl::Target(Method::DrawExtension(context))),
        );
        self.install_builtin_method(id, "drawBuffersWEBGL", method);
        self.webgl_state_mut(context).targets.extension = Some(id);
        Ok(Value::Object(id))
    }

    fn gl_object(&self, id: ObjectId) -> Option<&Resource> {
        if let ObjectKind::WebGlTarget(resource) = &self.objects[id.0].kind {
            Some(resource)
        } else {
            None
        }
    }
    fn gl_object_mut(&mut self, id: ObjectId) -> Option<&mut Resource> {
        if let ObjectKind::WebGlTarget(resource) = &mut self.objects[id.0].kind {
            Some(resource)
        } else {
            None
        }
    }
    fn gl_frame(&self, id: ObjectId) -> Option<&Frame> {
        self.gl_object(id)?.frame.as_deref()
    }

    fn gl_status(&self, binding: Option<ObjectId>) -> u32 {
        let Some(id) = binding else {
            return FRAMEBUFFER_COMPLETE;
        };
        let Some(frame) = self.gl_frame(id) else {
            return MISSING_ATTACHMENT;
        };
        let mut size = None;
        for &id in frame.colors.iter().flatten() {
            let Some(image) = self.gl_object(id).and_then(|r| r.image.as_ref()) else {
                return INCOMPLETE_ATTACHMENT;
            };
            let current = (image.width, image.height);
            if size.is_some_and(|size| size != current) {
                return INCOMPLETE_DIMENSIONS;
            }
            size = Some(current);
        }
        if size.is_none() {
            MISSING_ATTACHMENT
        } else {
            FRAMEBUFFER_COMPLETE
        }
    }

    pub(super) fn gl_parameter(&self, id: ObjectId, pname: u32) -> Option<Value> {
        let ObjectKind::WebGl(context) = &self.objects[id.0].kind else {
            return None;
        };
        let state = &context.targets;
        let expanded = context.webgl2 || state.extension.is_some();
        let binding = |id: Option<ObjectId>| id.map_or(Value::Null, Value::Object);
        Some(match pname {
            0x8ca6 => binding(state.draw),
            0x8caa if context.webgl2 => binding(state.read),
            0x8ca7 => binding(state.renderbuffer),
            0x8069 => binding(state.textures[state.unit]),
            0x84e0 => number(TEXTURE0 + state.unit as u32),
            0x0cf5 => number(state.unpack_alignment as u32),
            0x9240 => Value::Boolean(state.flip_y),
            0x9241 => Value::Boolean(state.premultiply),
            MAX_DRAW_BUFFERS | MAX_COLOR_ATTACHMENTS if expanded => number(COLOR_COUNT as u32),
            READ_BUFFER if context.webgl2 => number(if let Some(id) = state.read {
                self.gl_frame(id)?.read.map_or(NONE, |n| COLOR0 + n as u32)
            } else if state.read_back {
                BACK
            } else {
                NONE
            }),
            n if expanded && (DRAW0..DRAW0 + COLOR_COUNT as u32).contains(&n) => {
                let slot = (n - DRAW0) as usize;
                number(if let Some(id) = state.draw {
                    if self.gl_frame(id)?.draw[slot] {
                        COLOR0 + slot as u32
                    } else {
                        NONE
                    }
                } else if slot == 0 && state.draw_back {
                    BACK
                } else {
                    NONE
                })
            }
            _ => return None,
        })
    }

    pub(super) fn gl_draw_buffers(&mut self, id: ObjectId, value: Value) -> RuntimeResult<Value> {
        if !matches!(value, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "Expected a sequence of draw buffers").into());
        }
        let mut input = self.iterate(value)?;
        let mut buffers = Vec::new();
        while let Some(item) = input.next(self)? {
            if buffers.len() == COLOR_COUNT {
                return self.webgl_error(id, INVALID_VALUE);
            }
            buffers.push(to_u32(self.as_number(item)?));
        }
        if buffers
            .iter()
            .any(|&b| b != NONE && b != BACK && slot(b).is_none())
        {
            return self.webgl_error(id, INVALID_ENUM);
        }
        if let Some(target) = self.webgl_state_mut(id).targets.draw {
            let mut mask = [false; COLOR_COUNT];
            for (index, &b) in buffers.iter().enumerate() {
                if b != NONE && slot(b) != Some(index) {
                    return self.webgl_error(id, INVALID_OPERATION);
                }
                mask[index] = b != NONE;
            }
            if let Some(frame) = self.gl_object_mut(target).and_then(|r| r.frame.as_mut()) {
                frame.draw = mask;
            }
        } else {
            if !matches!(buffers.as_slice(), [BACK | NONE]) {
                return self.webgl_error(id, INVALID_OPERATION);
            }
            self.webgl_state_mut(id).targets.draw_back = buffers[0] == BACK;
        }
        Ok(Value::Undefined)
    }

    fn gl_numbers<const N: usize>(&mut self, args: &[Value]) -> RuntimeResult<[u32; N]> {
        let mut numbers = [0; N];
        for (index, value) in numbers.iter_mut().enumerate() {
            *value = to_u32(self.as_number(args.get(index).cloned().unwrap_or(Value::Undefined))?);
        }
        Ok(numbers)
    }

    fn gl_binding_arg(
        &self,
        id: ObjectId,
        kind: Kind,
        value: Option<&Value>,
    ) -> Result<Option<ObjectId>, u32> {
        let Some(Value::Object(object)) = value else {
            return match value {
                Some(Value::Null | Value::Undefined) | None => Ok(None),
                _ => Err(INVALID_OPERATION),
            };
        };
        let Some(resource) = self.gl_object(*object) else {
            return Err(INVALID_OPERATION);
        };
        if resource.kind != kind || resource.owner != id || resource.deleted {
            return Err(INVALID_OPERATION);
        }
        Ok(Some(*object))
    }

    fn gl_delete(&mut self, id: ObjectId, kind: Kind, object: ObjectId) -> RuntimeResult<Value> {
        let Some(resource) = self.gl_object_mut(object) else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        if resource.owner != id || resource.kind != kind {
            return self.webgl_error(id, INVALID_OPERATION);
        }
        if resource.deleted {
            return Ok(Value::Undefined);
        }
        resource.deleted = true;
        resource.frame = None;
        let targets = &mut self.webgl_state_mut(id).targets;
        for binding in [
            &mut targets.draw,
            &mut targets.read,
            &mut targets.renderbuffer,
        ]
        .into_iter()
        .chain(&mut targets.textures)
        {
            if *binding == Some(object) {
                *binding = None;
            }
        }
        // A texture or renderbuffer is automatically detached only from bound
        // framebuffers. Other frames retain its storage until detached or freed.
        for frame in [targets.draw, targets.read].into_iter().flatten() {
            if let Some(frame) = self.gl_object_mut(frame).and_then(|r| r.frame.as_mut()) {
                for color in &mut frame.colors {
                    if *color == Some(object) {
                        *color = None;
                    }
                }
            }
        }
        Ok(Value::Undefined)
    }

    fn gl_bind(
        &mut self,
        id: ObjectId,
        kind: Kind,
        target: u32,
        value: Option<&Value>,
    ) -> RuntimeResult<Value> {
        let object = match self.gl_binding_arg(id, kind, value) {
            Ok(object) => object,
            Err(error) => return self.webgl_error(id, error),
        };
        let context = self.webgl_state_mut(id);
        let state = &mut context.targets;
        match (kind, target) {
            (Kind::Framebuffer, FRAMEBUFFER) => {
                state.draw = object;
                state.read = object;
            }
            (Kind::Framebuffer, READ_FRAMEBUFFER) if context.webgl2 => state.read = object,
            (Kind::Framebuffer, DRAW_FRAMEBUFFER) if context.webgl2 => state.draw = object,
            (Kind::Texture, TEXTURE_2D) => state.textures[state.unit] = object,
            (Kind::Renderbuffer, RENDERBUFFER) => state.renderbuffer = object,
            _ => return self.webgl_error(id, INVALID_ENUM),
        }
        if let Some(resource) = object.and_then(|o| self.gl_object_mut(o)) {
            resource.bound = true;
        }
        Ok(Value::Undefined)
    }

    fn gl_attachment(
        &mut self,
        id: ObjectId,
        method: Method,
        args: &[Value],
    ) -> RuntimeResult<Value> {
        let [target, attachment, param] = self.gl_numbers(args)?;
        if matches!(method, Method::Attach(Kind::Texture)) {
            let [level] = self.gl_numbers(args.get(4..).unwrap_or_default())?;
            if level != 0 {
                return self.webgl_error(id, INVALID_VALUE);
            }
        }
        let context = self.webgl_state_mut(id);
        let Ok(binding) = context.targets.target(target, context.webgl2) else {
            return self.webgl_error(id, INVALID_ENUM);
        };
        let Some(binding) = binding else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        let Some(n) = slot(attachment)
            .filter(|&n| n == 0 || context.webgl2 || context.targets.extension.is_some())
        else {
            return self.webgl_error(id, INVALID_ENUM);
        };
        if let Method::Attach(kind) = method {
            if !matches!(
                (kind, param),
                (Kind::Texture, TEXTURE_2D) | (Kind::Renderbuffer, RENDERBUFFER)
            ) {
                return self.webgl_error(id, INVALID_ENUM);
            }
            let object = match self.gl_binding_arg(id, kind, args.get(3)) {
                Ok(object) => object,
                Err(error) => return self.webgl_error(id, error),
            };
            if object.is_some_and(|object| self.gl_object(object).is_none_or(|r| !r.bound)) {
                return self.webgl_error(id, INVALID_OPERATION);
            }
            self.gl_object_mut(binding)
                .unwrap()
                .frame
                .as_mut()
                .unwrap()
                .colors[n] = object;
            return Ok(Value::Undefined);
        }
        let object = self.gl_frame(binding).unwrap().colors[n];
        let kind = object.and_then(|o| self.gl_object(o)).map(|r| r.kind);
        Ok(match param {
            0x8cd0 => number(match kind {
                Some(Kind::Texture) => 0x1702,
                Some(Kind::Renderbuffer) => RENDERBUFFER,
                _ => NONE,
            }),
            0x8cd1 => object.map_or(Value::Null, Value::Object),
            0x8cd2 | 0x8cd3 if kind == Some(Kind::Texture) => number(0),
            _ => return self.webgl_error(id, INVALID_ENUM),
        })
    }

    pub(super) fn gl_target_native(
        &mut self,
        method: Method,
        id: ObjectId,
        args: &[Value],
    ) -> RuntimeResult<Value> {
        let webgl2 = self.webgl_state_mut(id).webgl2;
        if !webgl2
            && matches!(
                method,
                Method::DrawBuffers
                    | Method::ReadBuffer
                    | Method::TextureStorage
                    | Method::ClearBuffer
                    | Method::Blit
            )
        {
            return Err(Error::new(ErrorKind::Type, "WebGL2 context required").into());
        }
        match method {
            Method::Create(kind) => {
                let targets = &self.webgl.as_ref().unwrap().targets;
                let prototype = targets.objects[kind as usize];
                let resource = Resource {
                    owner: id,
                    kind,
                    bound: false,
                    deleted: false,
                    frame: (kind == Kind::Framebuffer).then(|| Box::new(Frame::new())),
                    image: None,
                    immutable: false,
                    format: 0x8056,
                    budget: targets.budget.clone(),
                };
                let object = self.object(ObjectKind::WebGlTarget(Box::new(resource)))?;
                self.objects[object.0].prototype = Some(prototype);
                return Ok(Value::Object(object));
            }
            Method::Is(kind) => {
                let object = self.gl_binding_arg(id, kind, args.first()).ok().flatten();
                return Ok(Value::Boolean(
                    object.is_some_and(|o| self.gl_object(o).is_some_and(|r| r.bound)),
                ));
            }
            Method::Bind(kind) => {
                let [target] = self.gl_numbers(args)?;
                return self.gl_bind(id, kind, target, args.get(1));
            }
            Method::Delete(kind) => {
                if let Some(Value::Object(object)) = args.first() {
                    return self.gl_delete(id, kind, *object);
                }
            }
            Method::ActiveTexture => {
                let [unit] = self.gl_numbers(args)?;
                if !(TEXTURE0..TEXTURE0 + TEXTURE_UNITS as u32).contains(&unit) {
                    return self.webgl_error(id, INVALID_ENUM);
                }
                self.webgl_state_mut(id).targets.unit = (unit - TEXTURE0) as usize;
            }
            Method::DrawBuffers | Method::DrawExtension(_) => {
                return self.gl_draw_buffers(id, args.first().cloned().unwrap_or(Value::Undefined));
            }
            Method::ReadBuffer => {
                let [value] = self.gl_numbers(args)?;
                if value != NONE && value != BACK && slot(value).is_none() {
                    return self.webgl_error(id, INVALID_ENUM);
                }
                if let Some(binding) = self.webgl_state_mut(id).targets.read {
                    if value == BACK {
                        return self.webgl_error(id, INVALID_OPERATION);
                    }
                    self.gl_object_mut(binding)
                        .unwrap()
                        .frame
                        .as_mut()
                        .unwrap()
                        .read = slot(value);
                } else {
                    if value != BACK && value != NONE {
                        return self.webgl_error(id, INVALID_OPERATION);
                    }
                    self.webgl_state_mut(id).targets.read_back = value == BACK;
                }
            }
            Method::Status => {
                let [target] = self.gl_numbers(args)?;
                let binding = self.webgl_state_mut(id).targets.target(target, webgl2);
                return match binding {
                    Ok(binding) => Ok(number(self.gl_status(binding))),
                    Err(error) => {
                        self.webgl_error(id, error)?;
                        Ok(number(0))
                    }
                };
            }
            Method::Attach(_) | Method::GetAttachment => {
                return self.gl_attachment(id, method, args);
            }
            Method::GetRenderbuffer => {
                let [target, pname] = self.gl_numbers(args)?;
                if target != RENDERBUFFER {
                    return self.webgl_error(id, INVALID_ENUM);
                }
                let Some(object) = self.webgl_state_mut(id).targets.renderbuffer else {
                    return self.webgl_error(id, INVALID_OPERATION);
                };
                let resource = self.gl_object(object).unwrap();
                return Ok(number(match pname {
                    0x8d42 => resource.image.as_ref().map_or(0, |i| i.width),
                    0x8d43 => resource.image.as_ref().map_or(0, |i| i.height),
                    0x8d44 => resource.format,
                    0x8d50..=0x8d53 => {
                        if resource.image.is_none() {
                            0
                        } else if resource.format == RGBA8 {
                            8
                        } else {
                            4
                        }
                    }
                    0x8d54 | 0x8d55 => 0,
                    _ => return self.webgl_error(id, INVALID_ENUM),
                }));
            }
            Method::RenderbufferStorage
            | Method::TextureImage
            | Method::TextureStorage
            | Method::TextureSubImage => return self.gl_storage(id, method, args),
            Method::ClearBuffer => return self.gl_clear_buffer(id, args),
            Method::Blit => return self.gl_blit(id, args),
        }
        Ok(Value::Undefined)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Surface {
    Canvas,
    Attachment(ObjectId),
}

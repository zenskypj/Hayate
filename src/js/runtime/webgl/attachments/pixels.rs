//! Row zero in GL is at the bottom. Keep straight RGBA for readback and the
//! compositor's premultiplied representation in sync, even at zero alpha.
use super::super::{COLOR_BUFFER_BIT, DEPTH_BUFFER_BIT, PACK_ALIGNMENT, STENCIL_BUFFER_BIT};
use super::*;

const UNPACK_ALIGNMENT: u32 = 0x0cf5;
const UNPACK_FLIP_Y: u32 = 0x9240;
const UNPACK_PREMULTIPLY_ALPHA: u32 = 0x9241;
const RGBA4: u32 = 0x8056;
const COLOR: u32 = 0x1800;
const NEAREST: u32 = 0x2600;
const LINEAR: u32 = 0x2601;

impl Realm {
    pub(in crate::js::runtime::webgl) fn gl_draw_targets(
        &self,
        context: &Context,
    ) -> Result<[Option<Surface>; COLOR_COUNT], u32> {
        let mut targets = [None; COLOR_COUNT];
        let Some(binding) = context.targets.draw else {
            targets[0] = context.targets.draw_back.then_some(Surface::Canvas);
            return Ok(targets);
        };
        if self.gl_status(Some(binding)) != FRAMEBUFFER_COMPLETE {
            return Err(INVALID_FRAMEBUFFER_OPERATION);
        }
        let frame = self
            .gl_frame(binding)
            .ok_or(INVALID_FRAMEBUFFER_OPERATION)?;
        for (index, target) in targets.iter_mut().enumerate() {
            if frame.draw[index] {
                *target = frame.colors[index].map(Surface::Attachment);
            }
        }
        Ok(targets)
    }

    pub(in crate::js::runtime::webgl) fn gl_read_target(
        &self,
        context: &Context,
    ) -> Result<Surface, u32> {
        let Some(binding) = context.targets.read else {
            return context
                .targets
                .read_back
                .then_some(Surface::Canvas)
                .ok_or(INVALID_OPERATION);
        };
        if self.gl_status(Some(binding)) != FRAMEBUFFER_COMPLETE {
            return Err(INVALID_FRAMEBUFFER_OPERATION);
        }
        let frame = self
            .gl_frame(binding)
            .ok_or(INVALID_FRAMEBUFFER_OPERATION)?;
        frame
            .read
            .and_then(|index| frame.colors[index])
            .map(Surface::Attachment)
            .ok_or(INVALID_OPERATION)
    }

    pub(in crate::js::runtime::webgl) fn gl_dimensions_for(
        &self,
        context: &Context,
        target: Surface,
    ) -> (u32, u32) {
        match target {
            Surface::Canvas => self.webgl_dimensions(context.node),
            Surface::Attachment(id) => self
                .gl_object(id)
                .and_then(|r| r.image.as_ref())
                .map_or((0, 0), |i| (i.width, i.height)),
        }
    }

    pub(in crate::js::runtime::webgl) fn gl_image(
        &self,
        context: &Context,
        target: Surface,
    ) -> Option<&Arc<RasterImage>> {
        match target {
            Surface::Canvas => self
                .dom
                .as_ref()?
                .document
                .canvas_images
                .get(&context.node)
                .filter(|image| (image.width, image.height) == self.webgl_dimensions(context.node)),
            Surface::Attachment(id) => self.gl_object(id)?.image.as_ref(),
        }
    }

    pub(in crate::js::runtime::webgl) fn gl_surface_mut(
        &mut self,
        context: &Context,
        target: Surface,
    ) -> Option<&mut RasterImage> {
        match target {
            Surface::Canvas => {
                let (width, height) = self.webgl_dimensions(context.node);
                let document = &mut self.dom.as_mut()?.document;
                document.revision = document.revision.wrapping_add(1);
                document.canvas_surface(context.node, width, height, true)
            }
            Surface::Attachment(id) => self.gl_object_mut(id)?.image.as_mut().map(Arc::make_mut),
        }
    }

    pub(in crate::js::runtime::webgl) fn gl_pixel_store(
        &mut self,
        id: ObjectId,
        name: u32,
        value: u32,
    ) -> RuntimeResult<Value> {
        let context = self.webgl_state_mut(id);
        match name {
            PACK_ALIGNMENT | UNPACK_ALIGNMENT if !matches!(value, 1 | 2 | 4 | 8) => {
                return self.webgl_error(id, INVALID_VALUE);
            }
            PACK_ALIGNMENT => context.pack_alignment = value as usize,
            UNPACK_ALIGNMENT => context.targets.unpack_alignment = value as usize,
            UNPACK_FLIP_Y => context.targets.flip_y = value != 0,
            UNPACK_PREMULTIPLY_ALPHA => context.targets.premultiply = value != 0,
            _ => {}
        }
        Ok(Value::Undefined)
    }

    pub(super) fn gl_storage(
        &mut self,
        id: ObjectId,
        method: Method,
        args: &[Value],
    ) -> RuntimeResult<Value> {
        let webgl2 = self.webgl_state_mut(id).webgl2;
        let render = matches!(method, Method::RenderbufferStorage);
        let allocate = matches!(method, Method::TextureStorage);
        let sub = matches!(method, Method::TextureSubImage);
        let mut offset = 0;
        let mut origin = [0, 0];
        let mut data = None;
        let (format, width, height) = match method {
            Method::RenderbufferStorage => {
                let [target, format, width, height] = self.gl_numbers(args)?;
                if target != RENDERBUFFER || !(format == RGBA4 || (format == RGBA8 && webgl2)) {
                    return self.webgl_error(id, INVALID_ENUM);
                }
                (format, width, height)
            }
            Method::TextureStorage => {
                let [target, levels, format, width, height] = self.gl_numbers(args)?;
                if target != TEXTURE_2D || format != RGBA8 {
                    return self.webgl_error(id, INVALID_ENUM);
                }
                if levels == 0 || width == 0 || height == 0 {
                    return self.webgl_error(id, INVALID_VALUE);
                }
                if levels > u32::BITS - width.max(height).leading_zeros() {
                    return self.webgl_error(id, INVALID_OPERATION);
                }
                (format, width, height)
            }
            _ => {
                // Typed RGBA views only. Element sources require a separate
                // origin-clean check and cannot be treated as byte buffers.
                if args.len() < 9 {
                    return self.webgl_error(id, INVALID_OPERATION);
                }
                let [target, level, a, b, c, d, external, ty] = self.gl_numbers(args)?;
                if target != TEXTURE_2D || external != RGBA || ty != UNSIGNED_BYTE {
                    return self.webgl_error(id, INVALID_ENUM);
                }
                if level != 0 || (!sub && d != 0) {
                    return self.webgl_error(id, INVALID_VALUE);
                }
                if webgl2 && args.len() > 9 {
                    [offset] = self.gl_numbers(&args[9..])?;
                }
                match args[8] {
                    Value::Object(object) if matches!(self.objects[object.0].kind,ObjectKind::TypedArray(view) if view.element==Element::U8) => {
                        data = Some(object)
                    }
                    Value::Null if !sub && offset == 0 => {}
                    _ => return self.webgl_error(id, INVALID_OPERATION),
                }
                if sub {
                    origin = [a, b];
                    (RGBA, c, d)
                } else {
                    if !(a == RGBA || (a == RGBA8 && webgl2)) {
                        return self.webgl_error(id, INVALID_ENUM);
                    }
                    (a, b, c)
                }
            }
        };
        if width > 16384 || height > 16384 {
            return self.webgl_error(id, INVALID_VALUE);
        }
        let state = &self.webgl_state_mut(id).targets;
        let binding = if render {
            state.renderbuffer
        } else {
            state.textures[state.unit]
        };
        let Some(binding) = binding else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        let flip = state.flip_y;
        let premultiply = state.premultiply;
        let stride = (width as usize * 4).next_multiple_of(state.unpack_alignment);
        let resource = self.gl_object(binding).unwrap();
        let pixels = u64::from(width) * u64::from(height);
        let total = resource.budget.get().saturating_sub(resource.pixels()) + pixels;
        if sub {
            let Some(image) = &resource.image else {
                return self.webgl_error(id, INVALID_OPERATION);
            };
            if origin[0].saturating_add(width) > image.width
                || origin[1].saturating_add(height) > image.height
            {
                return self.webgl_error(id, INVALID_VALUE);
            }
        } else {
            if resource.immutable {
                return self.webgl_error(id, INVALID_OPERATION);
            }
            if pixels > 8_000_000 || total > PAGE_ATTACHMENT_PIXELS {
                return self.webgl_error(id, OUT_OF_MEMORY);
            }
        }
        self.charge((pixels / 8) as usize + 1)?;
        let upload = if let Some(object) = data {
            let length = if pixels == 0 {
                0
            } else {
                (height as usize - 1) * stride + width as usize * 4
            };
            let Some(bytes) = self
                .buffer_source(object)
                .and_then(|v| v.get(offset as usize..))
                .and_then(|v| v.get(..length))
            else {
                return self.webgl_error(id, INVALID_OPERATION);
            };
            Some(bytes.to_vec())
        } else {
            None
        };
        let resource = self.gl_object_mut(binding).unwrap();
        if !sub {
            let image = if pixels == 0 {
                None
            } else {
                let Some(image) = RasterImage::transparent(width, height) else {
                    return self.webgl_error(id, OUT_OF_MEMORY);
                };
                Some(Arc::new(image))
            };
            resource.image = image;
            resource.format = format;
            resource.budget.set(total);
            resource.immutable = allocate;
        }
        if let (Some(upload), Some(image)) = (upload, resource.image.as_mut()) {
            let image = Arc::make_mut(image);
            let rgba = image
                .webgl_rgba
                .get_or_insert_with(|| vec![0; image.pixels.len()].into());
            for row in 0..height {
                let start =
                    ((image.height - 1 - origin[1] - row) * image.width + origin[0]) as usize * 4;
                let end = start + width as usize * 4;
                let src = if flip { height - 1 - row } else { row } as usize * stride;
                rgba[start..end].copy_from_slice(&upload[src..src + (end - start)]);
                for (pixel, out) in rgba[start..end]
                    .chunks_exact_mut(4)
                    .zip(image.pixels[start..end].chunks_exact_mut(4))
                {
                    if premultiply {
                        let a = u16::from(pixel[3]);
                        for c in &mut pixel[..3] {
                            *c = ((u16::from(*c) * a + 127) / 255) as u8;
                        }
                    }
                    out.copy_from_slice(&argb(pixel[0], pixel[1], pixel[2], pixel[3]));
                }
            }
        }
        Ok(Value::Undefined)
    }

    pub(super) fn gl_clear_buffer(&mut self, id: ObjectId, args: &[Value]) -> RuntimeResult<Value> {
        let [buffer, index] = self.gl_numbers(args)?;
        let [offset] = self.gl_numbers(args.get(3..).unwrap_or_default())?;
        if buffer != COLOR {
            return self.webgl_error(id, INVALID_ENUM);
        }
        if index as usize >= COLOR_COUNT {
            return self.webgl_error(id, INVALID_VALUE);
        }
        let Some(Value::Object(object)) = args.get(2) else {
            return Err(Error::new(ErrorKind::Type, "Expected a sequence of numbers").into());
        };
        let mut values = self.iterate(Value::Object(*object))?;
        let mut color = [0.; 4];
        for _ in 0..offset {
            self.charge(1)?;
            if values.next(self)?.is_none() {
                return self.webgl_error(id, INVALID_VALUE);
            }
        }
        for channel in &mut color {
            let Some(value) = values.next(self)? else {
                return self.webgl_error(id, INVALID_VALUE);
            };
            *channel = self.as_number(value)?.clamp(0., 1.);
        }
        let mut context = self.webgl_state_mut(id).clone();
        context.clear_color = color;
        let targets = match self.gl_draw_targets(&context) {
            Ok(targets) => targets,
            Err(error) => return self.webgl_error(id, error),
        };
        if let Some(target) = targets[index as usize] {
            if !self.webgl_clear(&context, target) {
                return self.webgl_error(id, OUT_OF_MEMORY);
            }
        }
        Ok(Value::Undefined)
    }

    pub(super) fn gl_blit(&mut self, id: ObjectId, args: &[Value]) -> RuntimeResult<Value> {
        let [sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, mask, filter] = self.gl_numbers(args)?;
        if !matches!(filter, NEAREST | LINEAR) {
            return self.webgl_error(id, INVALID_ENUM);
        }
        if mask & !(COLOR_BUFFER_BIT | DEPTH_BUFFER_BIT | STENCIL_BUFFER_BIT) != 0 {
            return self.webgl_error(id, INVALID_VALUE);
        }
        if mask & (DEPTH_BUFFER_BIT | STENCIL_BUFFER_BIT) != 0 && filter != NEAREST {
            return self.webgl_error(id, INVALID_OPERATION);
        }
        let context = self.webgl_state_mut(id).clone();
        let source = match self.gl_read_target(&context) {
            Ok(source) => source,
            Err(error) => return self.webgl_error(id, error),
        };
        let targets = match self.gl_draw_targets(&context) {
            Ok(targets) => targets,
            Err(error) => return self.webgl_error(id, error),
        };
        if mask & COLOR_BUFFER_BIT == 0 || dx0 == dx1 || dy0 == dy1 || sx0 == sx1 || sy0 == sy1 {
            return Ok(Value::Undefined);
        }
        if targets.contains(&Some(source)) {
            return self.webgl_error(id, INVALID_OPERATION);
        }
        let image = self.gl_image(&context, source).cloned();
        let input = image.as_ref().and_then(|i| i.webgl_rgba.as_deref());
        let (sw, sh) = self.gl_dimensions_for(&context, source);
        // Map destination pixel centers using the original rectangles, before
        // clipping. Negative and reversed coordinates can span the entire i32 range.
        let [sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1] =
            [sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1].map(|n| f64::from(n as i32));
        let x_scale = (sx1 - sx0) / (dx1 - dx0);
        let y_scale = (sy1 - sy0) / (dy1 - dy0);
        for target in targets.into_iter().flatten() {
            let (width, height) = self.gl_dimensions_for(&context, target);
            let (x0, y0, x1, y1) = context.clear_bounds(width as usize, height as usize);
            let xs = x0.max(dx0.min(dx1) as usize)..x1.min(dx0.max(dx1) as usize);
            let ys = y0.max(dy0.min(dy1) as usize)..y1.min(dy0.max(dy1) as usize);
            if xs.is_empty() || ys.is_empty() {
                continue;
            }
            self.charge(xs.len() * ys.len() / 8 + 1)?;
            let Some(image) = self.gl_surface_mut(&context, target) else {
                return self.webgl_error(id, OUT_OF_MEMORY);
            };
            let bytes = image
                .webgl_rgba
                .get_or_insert_with(|| vec![0; image.pixels.len()].into());
            for y in ys {
                let v = sy0 + (y as f64 + 0.5 - dy0) * y_scale;
                if !(0.0..sh as f64).contains(&v) {
                    continue;
                }
                for x in xs.clone() {
                    let u = sx0 + (x as f64 + 0.5 - dx0) * x_scale;
                    if !(0.0..sw as f64).contains(&u) {
                        continue;
                    }
                    let pixel = input.map_or([0; 4], |src| sample(src, sw, sh, u, v, filter));
                    let dest = ((height as usize - 1 - y) * width as usize + x) * 4;
                    bytes[dest..dest + 4].copy_from_slice(&pixel);
                    image.pixels[dest..dest + 4]
                        .copy_from_slice(&argb(pixel[0], pixel[1], pixel[2], pixel[3]));
                }
            }
        }
        Ok(Value::Undefined)
    }
}

fn sample(data: &[u8], width: u32, height: u32, x: f64, y: f64, filter: u32) -> [u8; 4] {
    let get = |x: u32, y: u32| {
        let offset = ((height - 1 - y.min(height - 1)) * width + x.min(width - 1)) as usize * 4;
        &data[offset..offset + 4]
    };
    if filter == NEAREST {
        return get(x as u32, y as u32).try_into().unwrap();
    }
    let x = (x - 0.5).max(0.);
    let y = (y - 0.5).max(0.);
    let (i, j) = (x as u32, y as u32);
    let (a, b, c, d) = (get(i, j), get(i + 1, j), get(i, j + 1), get(i + 1, j + 1));
    std::array::from_fn(|k| {
        let lerp = |v: u8, w: u8| v as f64 * (1. - x.fract()) + w as f64 * x.fract();
        (lerp(a[k], b[k]) * (1. - y.fract()) + lerp(c[k], d[k]) * y.fract()).round() as u8
    })
}

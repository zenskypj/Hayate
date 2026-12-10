use std::sync::atomic::AtomicU64;

use crate::html::{NodeId, canvas::dimension};

use super::{
    Arc, AtomicBool, Class, Device, Method, ObjectId, Ordering, Realm, Resource, RuntimeResult,
    Value, invalid,
};

const MAX_FRAME_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DIMENSION: u32 = 2048;

#[derive(Debug)]
pub(super) struct Canvas {
    node: NodeId,
    format: wgpu::TextureFormat,
    opaque: bool,
    frame: Option<(ObjectId, Arc<Frame>)>,
}

impl Canvas {
    pub(super) fn trace(&self, mark: &mut super::super::gc::Mark) {
        if let Some((id, _)) = self.frame {
            mark.object(id);
        }
    }

    fn discard(&mut self) {
        if let Some((_, frame)) = self.frame.take() {
            frame.retire();
        }
    }
}

#[derive(Debug)]
pub(super) struct Frame {
    node: NodeId,
    texture: wgpu::Texture,
    opaque: bool,
    retired: AtomicBool,
    budget: Arc<AtomicU64>,
    bytes: u64,
}

impl Frame {
    fn retire(&self) {
        if !self.retired.swap(true, Ordering::Relaxed) {
            self.texture.destroy();
            self.budget.fetch_sub(self.bytes, Ordering::Relaxed);
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.retire();
    }
}

fn format(value: &Value) -> RuntimeResult<wgpu::TextureFormat> {
    if *value == Value::String("bgra8unorm".into()) {
        Ok(wgpu::TextureFormat::Bgra8Unorm)
    } else if *value == Value::String("rgba8unorm".into()) {
        Ok(wgpu::TextureFormat::Rgba8Unorm)
    } else {
        Err(invalid("canvas format must be bgra8unorm or rgba8unorm").into())
    }
}

impl Realm {
    pub(in crate::js::runtime) fn is_gpu_canvas(&self, id: ObjectId) -> bool {
        self.gpu_ref(&Value::Object(id))
            .is_ok_and(|object| matches!(object.resource, Resource::Canvas(_)))
    }

    pub(in crate::js::runtime) fn new_gpu_canvas(
        &mut self,
        node: NodeId,
        canvas: Value,
    ) -> RuntimeResult<ObjectId> {
        let id = self.gpu_new(
            Class::Canvas,
            None,
            Resource::Canvas(Canvas {
                node,
                format: wgpu::TextureFormat::Bgra8Unorm,
                opaque: true,
                frame: None,
            }),
        )?;
        self.set_property(id, "canvas".into(), canvas)?;
        self.objects[id.0].descriptors.insert(
            "canvas".into(),
            super::super::properties::Attributes::data(false, true, true),
        );
        Ok(id)
    }

    pub(super) fn webgpu_render(
        &mut self,
        method: Method,
        id: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if matches!(method, Method::CanvasConfigure | Method::CanvasUnconfigure) {
            self.require_gpu_resource(id, |resource| matches!(resource, Resource::Canvas(_)))?;
            let configuration = if matches!(method, Method::CanvasConfigure) {
                let desc = arg(0);
                let device = self.gpu_field(&desc, "device")?;
                let format = format(&self.gpu_field(&desc, "format")?)?;
                let alpha = self.gpu_field(&desc, "alphaMode")?;
                let opaque = match alpha {
                    Value::Undefined => true,
                    value if value == Value::String("opaque".into()) => true,
                    value if value == Value::String("premultiplied".into()) => false,
                    _ => return Err(invalid("unknown WebGPU canvas alpha mode").into()),
                };
                let object = self.gpu_ref(&device)?;
                if !matches!(object.resource, Resource::Device) {
                    return Err(invalid("GPUDevice required").into());
                }
                Some((object.device.clone().unwrap(), format, opaque))
            } else {
                None
            };
            let object = self.gpu_mut(id);
            let Resource::Canvas(canvas) = &mut object.resource else {
                unreachable!()
            };
            canvas.discard();
            if let Some((device, format, opaque)) = configuration {
                object.device = Some(device);
                canvas.format = format;
                canvas.opaque = opaque;
            } else {
                object.device = None;
            }
            let node = canvas.node;
            let document = &mut self.dom.as_mut().unwrap().document;
            document.canvas_images.remove(&node);
            document.revision = document.revision.wrapping_add(1);
            return Ok(Value::Undefined);
        }

        let object = self.gpu_ref(&Value::Object(id))?;
        let device = object
            .device
            .clone()
            .ok_or_else(|| invalid("WebGPU graphics device required"))?;
        let (class, resource) = match method {
            Method::CurrentTexture => {
                return self.gpu_current_texture(id, device).map(Value::Object);
            }
            Method::CreateView => {
                let Resource::Texture(frame) = &object.resource else {
                    return Err(invalid("GPUTexture required").into());
                };
                if frame.retired.load(Ordering::Relaxed) || !arg(0).nullish() {
                    return Err(invalid("expired texture or unsupported view descriptor").into());
                }
                let view = device.checked(|| frame.texture.create_view(&Default::default()))?;
                (
                    Class::TextureView,
                    Resource::TextureView(view, frame.clone()),
                )
            }
            Method::CreateRenderPipeline => {
                self.require_gpu_resource(id, |resource| matches!(resource, Resource::Device))?;
                let pipeline = self.gpu_render_pipeline(&device, arg(0))?;
                (Class::RenderPipeline, Resource::RenderPipeline(pipeline))
            }
            Method::BeginRender => {
                let attachment = self.gpu_field(&arg(0), "colorAttachments")?;
                let entries = self.gpu_sequence(attachment)?;
                let [attachment] = entries.as_slice() else {
                    return Err(invalid("a single canvas color attachment is required").into());
                };
                let view = self.gpu_field(attachment, "view")?;
                let load = self.gpu_field(attachment, "loadOp")?;
                let store = self.gpu_field(attachment, "storeOp")?;
                let load = if load == Value::String("load".into()) {
                    wgpu::LoadOp::Load
                } else if load == Value::String("clear".into()) {
                    let color = self.gpu_field(attachment, "clearValue")?;
                    wgpu::LoadOp::Clear(self.gpu_color(color)?)
                } else {
                    return Err(invalid("unknown color attachment loadOp").into());
                };
                let store = if store == Value::String("store".into()) {
                    wgpu::StoreOp::Store
                } else if store == Value::String("discard".into()) {
                    wgpu::StoreOp::Discard
                } else {
                    return Err(invalid("unknown color attachment storeOp").into());
                };
                let Resource::TextureView(view, frame) = self.gpu_same_device(&device, &view)?
                else {
                    return Err(invalid("canvas texture view required").into());
                };
                if frame.retired.load(Ordering::Relaxed) {
                    return Err(invalid("expired canvas texture").into());
                }
                let (view, frame) = (view.clone(), frame.clone());
                let (encoder, active) = self.gpu_encoder(id)?;
                let pass = device
                    .checked(|| {
                        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations { load, store },
                            })],
                            ..Default::default()
                        })
                    })?
                    .forget_lifetime();
                active.store(true, Ordering::Relaxed);
                let active = active.clone();
                let Resource::Encoder(_, _, frames) = &mut self.gpu_mut(id).resource else {
                    unreachable!()
                };
                if !frames.iter().any(|existing| Arc::ptr_eq(existing, &frame)) {
                    frames.push(frame);
                }
                (Class::RenderPass, Resource::RenderPass(Some(pass), active))
            }
            Method::RenderSetPipeline => {
                let value = arg(0);
                let Resource::RenderPipeline(pipeline) = self.gpu_same_device(&device, &value)?
                else {
                    return Err(invalid("GPURenderPipeline required").into());
                };
                let pipeline = pipeline.clone();
                let pass = self.gpu_render_pass(id)?;
                device.checked(|| pass.set_pipeline(&pipeline))?;
                return Ok(Value::Undefined);
            }
            Method::RenderDraw => {
                let vertices = self.gpu_u32(arg(0))?;
                let instances = if arg(1) == Value::Undefined {
                    1
                } else {
                    self.gpu_u32(arg(1))?
                };
                let first_vertex = if arg(2) == Value::Undefined {
                    0
                } else {
                    self.gpu_u32(arg(2))?
                };
                let first_instance = if arg(3) == Value::Undefined {
                    0
                } else {
                    self.gpu_u32(arg(3))?
                };
                if u64::from(vertices) * u64::from(instances) > 1_000_000 {
                    return Err(invalid("render draw exceeds the implementation limit").into());
                }
                let end_vertex = first_vertex
                    .checked_add(vertices)
                    .ok_or_else(|| invalid("vertex range overflow"))?;
                let end_instance = first_instance
                    .checked_add(instances)
                    .ok_or_else(|| invalid("instance range overflow"))?;
                let pass = self.gpu_render_pass(id)?;
                device.checked(|| {
                    pass.draw(first_vertex..end_vertex, first_instance..end_instance)
                })?;
                return Ok(Value::Undefined);
            }
            Method::RenderEnd => {
                let Resource::RenderPass(pass, active) = &mut self.gpu_mut(id).resource else {
                    return Err(invalid("GPURenderPassEncoder required").into());
                };
                let pass = pass
                    .take()
                    .ok_or_else(|| invalid("render pass already ended"))?;
                let result = device.checked(|| drop(pass));
                active.store(false, Ordering::Relaxed);
                result?;
                return Ok(Value::Undefined);
            }
            _ => return Err(invalid("unsupported WebGPU graphics command").into()),
        };
        self.gpu_new(class, Some(device), resource)
            .map(Value::Object)
    }

    fn gpu_render_pass(&mut self, id: ObjectId) -> RuntimeResult<&mut wgpu::RenderPass<'static>> {
        if let Resource::RenderPass(Some(pass), _) = &mut self.gpu_mut(id).resource {
            return Ok(pass);
        }
        Err(invalid("GPURenderPassEncoder is not available").into())
    }

    fn gpu_render_pipeline(
        &mut self,
        device: &Arc<Device>,
        desc: Value,
    ) -> RuntimeResult<wgpu::RenderPipeline> {
        if self.gpu_field(&desc, "layout")? != Value::String("auto".into()) {
            return Err(invalid("only automatic render pipeline layouts are supported").into());
        }
        let vertex = self.gpu_field(&desc, "vertex")?;
        let fragment = self.gpu_field(&desc, "fragment")?;
        let (vertex_module, vertex_entry) = self.gpu_shader_stage(device, &vertex)?;
        let (fragment_module, fragment_entry) = self.gpu_shader_stage(device, &fragment)?;
        let targets = self.gpu_field(&fragment, "targets")?;
        let targets = self.gpu_sequence(targets)?;
        let [target] = targets.as_slice() else {
            return Err(invalid("a single color target is required").into());
        };
        let targets = [Some(wgpu::ColorTargetState::from(format(
            &self.gpu_field(target, "format")?,
        )?))];
        device.checked(|| {
            device
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: None,
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &vertex_module,
                        entry_point: vertex_entry.as_deref(),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &fragment_module,
                        entry_point: fragment_entry.as_deref(),
                        compilation_options: Default::default(),
                        targets: &targets,
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                })
        })
    }

    fn gpu_shader_stage(
        &mut self,
        device: &Arc<Device>,
        value: &Value,
    ) -> RuntimeResult<(wgpu::ShaderModule, Option<String>)> {
        let module = self.gpu_field(value, "module")?;
        let entry = self.gpu_field(value, "entryPoint")?;
        let entry = if entry == Value::Undefined {
            None
        } else {
            Some(self.as_string(entry)?.to_string_lossy())
        };
        let Resource::Shader(module) = self.gpu_same_device(device, &module)? else {
            return Err(invalid("GPUShaderModule required").into());
        };
        Ok((module.clone(), entry))
    }

    fn gpu_color(&mut self, color: Value) -> RuntimeResult<wgpu::Color> {
        if color == Value::Undefined {
            return Ok(wgpu::Color::TRANSPARENT);
        }
        let mut channels = [0.0; 4];
        let Value::Object(id) = color else {
            return Err(invalid("GPUColor required").into());
        };
        let positional = !self.gpu_field(&color, "length")?.nullish();
        if positional && self.array_like_length(id)? != 4 {
            return Err(invalid("GPUColor requires four components").into());
        }
        for (index, (value, name)) in channels.iter_mut().zip(["r", "g", "b", "a"]).enumerate() {
            let component = if positional {
                self.gpu_field(&color, &index.to_string())?
            } else {
                self.gpu_field(&color, name)?
            };
            *value = self.as_number(component)?;
            if !value.is_finite() {
                return Err(invalid("GPUColor components must be finite").into());
            }
        }
        let [r, g, b, a] = channels;
        Ok(wgpu::Color { r, g, b, a })
    }

    fn gpu_current_texture(
        &mut self,
        id: ObjectId,
        device: Arc<Device>,
    ) -> RuntimeResult<ObjectId> {
        let Resource::Canvas(canvas) = &self.gpu_ref(&Value::Object(id))?.resource else {
            return Err(invalid("GPUCanvasContext required").into());
        };
        let (node, format, opaque) = (canvas.node, canvas.format, canvas.opaque);
        let (width, height) = self.gpu_canvas_size(node)?;
        if let Some((id, frame)) = &canvas.frame
            && !frame.retired.load(Ordering::Relaxed)
            && frame.texture.width() == width
            && frame.texture.height() == height
        {
            return Ok(*id);
        }
        let Resource::Canvas(canvas) = &mut self.gpu_mut(id).resource else {
            unreachable!()
        };
        canvas.discard();
        let bytes = u64::from(width) * u64::from(height) * 4;
        let budget = self.gpu.frames.clone();
        budget
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                (used + bytes <= MAX_FRAME_BYTES).then_some(used + bytes)
            })
            .map_err(|_| invalid("WebGPU canvas texture budget exceeded"))?;
        let texture = device.checked(|| {
            device.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        });
        let texture = match texture {
            Ok(texture) => texture,
            Err(error) => {
                budget.fetch_sub(bytes, Ordering::Relaxed);
                return Err(error);
            }
        };
        let frame = Arc::new(Frame {
            node,
            texture,
            opaque,
            retired: AtomicBool::new(false),
            budget,
            bytes,
        });
        let texture = self.gpu_new(
            Class::Texture,
            Some(device),
            Resource::Texture(frame.clone()),
        )?;
        let Resource::Canvas(canvas) = &mut self.gpu_mut(id).resource else {
            unreachable!()
        };
        canvas.frame = Some((texture, frame));
        Ok(texture)
    }

    fn gpu_canvas_size(&self, node: NodeId) -> RuntimeResult<(u32, u32)> {
        let canvas = self.dom.as_ref().unwrap().document.node(node);
        let width = dimension(canvas, true);
        let height = dimension(canvas, false);
        if !(1..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {
            return Err(invalid("WebGPU canvas dimensions exceed the implementation limit").into());
        }
        Ok((width, height))
    }

    pub(super) fn present_gpu_frames(
        &mut self,
        device: &Device,
        frames: Vec<Arc<Frame>>,
    ) -> RuntimeResult<()> {
        for frame in frames {
            let result = self.present_gpu_frame(device, &frame);
            frame.retire();
            result?;
        }
        Ok(())
    }

    fn present_gpu_frame(&mut self, device: &Device, frame: &Frame) -> RuntimeResult<()> {
        let width = frame.texture.width();
        let height = frame.texture.height();
        if frame.retired.load(Ordering::Relaxed)
            || self.gpu_canvas_size(frame.node).ok() != Some((width, height))
        {
            return Ok(());
        }
        let (buffer, row) = device.read_texture(&frame.texture)?;
        let document = &mut self.dom.as_mut().unwrap().document;
        let Some(image) = document.canvas_surface(frame.node, width, height, false) else {
            return Err(invalid("WebGPU presentation exceeds the canvas memory budget").into());
        };
        {
            let pixels = buffer.slice(..).get_mapped_range();
            for (source, dest) in pixels
                .chunks_exact(row as usize)
                .zip(image.pixels.chunks_exact_mut(width as usize * 4))
            {
                for (source, dest) in source.chunks_exact(4).zip(dest.chunks_exact_mut(4)) {
                    let [mut r, g, mut b, mut a] = [source[0], source[1], source[2], source[3]];
                    if frame.texture.format() == wgpu::TextureFormat::Bgra8Unorm {
                        std::mem::swap(&mut r, &mut b);
                    }
                    if frame.opaque {
                        a = 255;
                    }
                    dest.copy_from_slice(
                        &u32::from_be_bytes([a, r.min(a), g.min(a), b.min(a)]).to_ne_bytes(),
                    );
                }
            }
        }
        buffer.unmap();
        document.revision = document.revision.wrapping_add(1);
        Ok(())
    }
}

impl Device {
    pub(in crate::js::runtime) fn read_texture(
        &self,
        texture: &wgpu::Texture,
    ) -> RuntimeResult<(wgpu::Buffer, u32)> {
        let width = texture.width();
        let height = texture.height();
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.checked(|| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row) * u64::from(height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        })?;
        self.checked(|| {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                texture.size(),
            );
            self.queue.submit([encoder.finish()]);
        })?;
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = send.send(result);
            });
        self.wait().map_err(invalid)?;
        receive
            .try_recv()
            .map_err(|error| invalid(error.to_string()))?
            .map_err(|error| invalid(error.to_string()))?;
        Ok((buffer, row))
    }
}

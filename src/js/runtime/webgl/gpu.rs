use std::{borrow::Cow, cell::RefCell, rc::Rc, sync::OnceLock};

use super::{Context, INVALID_ENUM, INVALID_OPERATION, INVALID_VALUE, Method as WebGlMethod, argb};
use crate::js::runtime::{
    Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    webgpu::{Device, instance},
};

const VERTEX_SHADER: u32 = 0x8b31;
const FRAGMENT_SHADER: u32 = 0x8b30;
const SHADER_TYPE: u32 = 0x8b4f;
const DELETE_STATUS: u32 = 0x8b80;
const ATTACHED_SHADERS: u32 = 0x8b85;
const TRIANGLES: u32 = 0x0004;

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    IsShader,
    IsProgram,
    DeleteProgram,
    DeleteShader,
    Detach,
    CreateShader,
    Source,
    Compile,
    ShaderParameter,
    ShaderInfo,
    GetSource,
    CreateProgram,
    Attach,
    Link,
    ProgramParameter,
    ProgramInfo,
    Use,
    DrawArrays,
}

#[derive(Clone, Debug, Default)]
pub(super) struct State {
    owner: Rc<()>,
    current: Option<Rc<RefCell<Program>>>,
    gpu_used: bool,
}

#[derive(Clone, Debug)]
pub(in crate::js::runtime) enum Resource {
    Shader(Rc<()>, Rc<RefCell<Shader>>),
    Program(Rc<()>, Rc<RefCell<Program>>),
}

#[derive(Debug)]
pub(in crate::js::runtime) struct Shader {
    deleted: bool,
    attachments: usize,
    stage: u32,
    source: String,
    module: Option<wgpu::ShaderModule>,
    log: String,
}

#[derive(Debug, Default)]
pub(in crate::js::runtime) struct Program {
    deleted: bool,
    vertex: Option<Rc<RefCell<Shader>>>,
    fragment: Option<Rc<RefCell<Shader>>>,
    pipeline: Option<wgpu::RenderPipeline>,
    color_mask: Option<[bool; 4]>,
    log: String,
}

fn device() -> Option<&'static Device> {
    static DEVICE: OnceLock<Option<Device>> = OnceLock::new();
    DEVICE
        .get_or_init(|| {
            let adapter = pollster::block_on(
                instance().request_adapter(&wgpu::RequestAdapterOptions::default()),
            )
            .ok()?;
            let (device, queue) =
                pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                    required_limits: wgpu::Limits::downlevel_defaults(),
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                    ..Default::default()
                }))
                .ok()?;
            device.on_uncaptured_error(std::sync::Arc::new(|error| {
                eprintln!("Hayate WebGL: {error}")
            }));
            Some(Device { device, queue })
        })
        .as_ref()
}

impl State {
    pub(super) fn renderer(&self) -> &'static str {
        if self.gpu_used {
            "Hayate Vulkan renderer"
        } else {
            "Hayate software color buffer"
        }
    }
}

impl Shader {
    fn live(&self) -> bool {
        !self.deleted || self.attachments != 0
    }

    fn detach(&mut self) {
        self.attachments -= 1;
        self.release_if_unused();
    }

    fn release_if_unused(&mut self) {
        if !self.live() {
            self.module = None;
            self.source = String::new();
            self.log = String::new();
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        for shader in self.vertex.iter().chain(self.fragment.iter()) {
            shader.borrow_mut().detach();
        }
    }
}

impl State {
    fn bind_program(&mut self, next: Option<Rc<RefCell<Program>>>) {
        if let Some(old) = self.current.take()
            && !next.as_ref().is_some_and(|p| Rc::ptr_eq(p, &old))
        {
            let mut old = old.borrow_mut();
            if old.deleted {
                old.release();
            }
        }
        self.current = next;
    }
}

impl Program {
    fn release(&mut self) {
        *self = Self {
            deleted: true,
            vertex: None,
            fragment: None,
            pipeline: None,
            color_mask: None,
            log: String::new(),
        };
    }

    fn pipeline(&self, device: &Device, mask: [bool; 4]) -> Result<wgpu::RenderPipeline, String> {
        let vertex = self
            .vertex
            .as_ref()
            .ok_or("no vertex shader attached")?
            .borrow();
        let fragment = self
            .fragment
            .as_ref()
            .ok_or("no fragment shader attached")?
            .borrow();
        let vertex = vertex
            .module
            .as_ref()
            .ok_or("vertex shader has not compiled")?;
        let fragment = fragment
            .module
            .as_ref()
            .ok_or("fragment shader has not compiled")?;
        let write_mask = mask
            .into_iter()
            .zip([
                wgpu::ColorWrites::RED,
                wgpu::ColorWrites::GREEN,
                wgpu::ColorWrites::BLUE,
                wgpu::ColorWrites::ALPHA,
            ])
            .filter_map(|(enabled, channel)| enabled.then_some(channel))
            .fold(wgpu::ColorWrites::empty(), |all, channel| all | channel);
        device
            .checked(|| {
                let layout = device
                    .device
                    .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor::default());
                device
                    .device
                    .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: None,
                        layout: Some(&layout),
                        vertex: wgpu::VertexState {
                            module: vertex,
                            entry_point: Some("main"),
                            buffers: &[],
                            compilation_options: Default::default(),
                        },
                        fragment: Some(wgpu::FragmentState {
                            module: fragment,
                            entry_point: Some("main"),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format: wgpu::TextureFormat::Rgba8Unorm,
                                blend: None,
                                write_mask,
                            })],
                        }),
                        primitive: Default::default(),
                        depth_stencil: None,
                        multisample: Default::default(),
                        multiview_mask: None,
                        cache: None,
                    })
            })
            .map_err(|error| format!("{error:?}"))
    }
}

fn shader_source(shader: &Shader, webgl2: bool) -> Result<String, String> {
    let trimmed = shader.source.trim_start();
    let (version, body) = if trimmed.starts_with("#version") {
        let (line, remaining) = trimmed
            .split_once('\n')
            .ok_or("missing shader source after version")?;
        (
            line.split_whitespace()
                .skip(1)
                .collect::<Vec<_>>()
                .join(" "),
            remaining,
        )
    } else {
        ("100".into(), shader.source.as_str())
    };
    if version != "100" && !(webgl2 && version == "300 es") {
        return Err("expected GLSL ES 1.00 or 3.00 in a WebGL2 context".into());
    }
    static BUILTINS: OnceLock<regex::Regex> = OnceLock::new();
    let builtins = BUILTINS.get_or_init(|| {
        regex::Regex::new(r"\b(gl_VertexID|gl_InstanceID|gl_FragColor)\b").unwrap()
    });
    let body = builtins.replace_all(body, |found: &regex::Captures<'_>| match &found[0] {
        "gl_VertexID" => "gl_VertexIndex",
        "gl_InstanceID" => "gl_InstanceIndex",
        _ => "_hayate_fragment_color",
    });
    if shader.stage == FRAGMENT_SHADER && version == "100" {
        return Ok(format!(
            "#version 450\nlayout(location = 0) out vec4 _hayate_fragment_color;\n{body}"
        ));
    }
    Ok(format!("#version 450\n{body}"))
}

impl Realm {
    pub(super) fn install_webgl_gpu_methods(&mut self, webgl: ObjectId, webgl2: ObjectId) {
        for (name, method, arity) in [
            ("isShader", Method::IsShader, 1),
            ("isProgram", Method::IsProgram, 1),
            ("deleteShader", Method::DeleteShader, 1),
            ("deleteProgram", Method::DeleteProgram, 1),
            ("detachShader", Method::Detach, 2),
            ("createShader", Method::CreateShader, 1),
            ("shaderSource", Method::Source, 2),
            ("compileShader", Method::Compile, 1),
            ("getShaderParameter", Method::ShaderParameter, 2),
            ("getShaderInfoLog", Method::ShaderInfo, 1),
            ("getShaderSource", Method::GetSource, 1),
            ("createProgram", Method::CreateProgram, 0),
            ("attachShader", Method::Attach, 2),
            ("linkProgram", Method::Link, 1),
            ("getProgramParameter", Method::ProgramParameter, 2),
            ("getProgramInfoLog", Method::ProgramInfo, 1),
            ("useProgram", Method::Use, 1),
            ("drawArrays", Method::DrawArrays, 3),
        ] {
            let function =
                self.function_builtin(name, arity, Native::WebGl(WebGlMethod::Gpu(method)));
            for prototype in [webgl, webgl2] {
                self.install_builtin_method(prototype, name, function);
            }
        }
    }

    fn gl_resource(&self, value: Value, context: &Context) -> Option<Resource> {
        let Value::Object(id) = value else {
            return None;
        };
        let ObjectKind::WebGlResource(resource) = &self.objects[id.0].kind else {
            return None;
        };
        let owner = match resource {
            Resource::Program(owner, _) | Resource::Shader(owner, _) => owner,
        };
        Rc::ptr_eq(owner, &context.gpu.owner).then(|| resource.clone())
    }

    pub(super) fn webgl_gpu_native(
        &mut self,
        method: Method,
        id: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        let context = self.webgl_state_mut(id).clone();
        let current = |program: &Rc<RefCell<Program>>| {
            context
                .gpu
                .current
                .as_ref()
                .is_some_and(|bound| Rc::ptr_eq(bound, program))
        };
        match method {
            Method::IsProgram | Method::IsShader => {
                let live = match (method, self.gl_resource(arg(0), &context)) {
                    (Method::IsProgram, Some(Resource::Program(_, p))) => {
                        !p.borrow().deleted || current(&p)
                    }
                    (Method::IsShader, Some(Resource::Shader(_, s))) => {
                        let s = s.borrow();
                        s.live()
                    }
                    _ => false,
                };
                return Ok(Value::Boolean(live));
            }
            Method::DeleteProgram | Method::DeleteShader if arg(0).nullish() => {}
            Method::DeleteProgram => {
                let Some(Resource::Program(_, p)) = self.gl_resource(arg(0), &context) else {
                    return self.webgl_error(id, INVALID_OPERATION);
                };
                if current(&p) {
                    p.borrow_mut().deleted = true;
                } else {
                    p.borrow_mut().release();
                }
            }
            Method::DeleteShader => {
                let Some(Resource::Shader(_, shader)) = self.gl_resource(arg(0), &context) else {
                    return self.webgl_error(id, INVALID_OPERATION);
                };
                let mut shader = shader.borrow_mut();
                shader.deleted = true;
                shader.release_if_unused();
            }
            Method::CreateShader => {
                let stage = crate::js::runtime::to_u32(self.as_number(arg(0))?);
                if !matches!(stage, VERTEX_SHADER | FRAGMENT_SHADER) {
                    self.webgl_error(id, INVALID_ENUM)?;
                    return Ok(Value::Null);
                }
                let resource = Resource::Shader(
                    context.gpu.owner,
                    Rc::new(RefCell::new(Shader {
                        deleted: false,
                        attachments: 0,
                        stage,
                        source: String::new(),
                        module: None,
                        log: String::new(),
                    })),
                );
                return self
                    .object(ObjectKind::WebGlResource(resource))
                    .map(Value::Object);
            }
            Method::CreateProgram => {
                let resource = Resource::Program(context.gpu.owner, Rc::default());
                return self
                    .object(ObjectKind::WebGlResource(resource))
                    .map(Value::Object);
            }
            Method::Source
            | Method::Compile
            | Method::ShaderParameter
            | Method::ShaderInfo
            | Method::GetSource => {
                let Some(Resource::Shader(_, shader)) = self.gl_resource(arg(0), &context) else {
                    self.webgl_error(id, INVALID_OPERATION)?;
                    return Ok(Value::Null);
                };
                if !shader.borrow().live() {
                    self.webgl_error(id, INVALID_VALUE)?;
                    return Ok(Value::Null);
                }
                match method {
                    Method::Source => {
                        let source = self.as_string(arg(1))?.to_string_lossy();
                        if source.len() > 64 * 1024 {
                            return self.webgl_error(id, INVALID_VALUE);
                        }
                        shader.borrow_mut().source = source;
                    }
                    Method::Compile => {
                        let mut shader = shader.borrow_mut();
                        let result = shader_source(&shader, context.webgl2).and_then(|source| {
                            let device = device().ok_or("Vulkan adapter unavailable")?;
                            let stage = if shader.stage == VERTEX_SHADER {
                                wgpu::naga::ShaderStage::Vertex
                            } else {
                                wgpu::naga::ShaderStage::Fragment
                            };
                            device
                                .checked(|| {
                                    device.device.create_shader_module(
                                        wgpu::ShaderModuleDescriptor {
                                            label: None,
                                            source: wgpu::ShaderSource::Glsl {
                                                shader: Cow::Owned(source),
                                                stage,
                                                defines: &[],
                                            },
                                        },
                                    )
                                })
                                .map_err(|error| format!("{error:?}"))
                        });
                        shader.module = None;
                        shader.log.clear();
                        match result {
                            Ok(module) => {
                                shader.module = Some(module);
                                self.webgl_state_mut(id).gpu.gpu_used = true;
                            }
                            Err(log) => shader.log = log,
                        }
                    }
                    Method::ShaderParameter => {
                        let name = crate::js::runtime::to_u32(self.as_number(arg(1))?);
                        let shader = shader.borrow();
                        return Ok(match name {
                            DELETE_STATUS => Value::Boolean(shader.deleted),
                            super::COMPILE_STATUS => Value::Boolean(shader.module.is_some()),
                            SHADER_TYPE => Value::Number(f64::from(shader.stage)),
                            _ => Value::Null,
                        });
                    }
                    Method::ShaderInfo => {
                        return Ok(Value::String(shader.borrow().log.as_str().into()));
                    }
                    Method::GetSource => {
                        return Ok(Value::String(shader.borrow().source.as_str().into()));
                    }
                    _ => unreachable!(),
                }
            }
            Method::Use if arg(0) == Value::Null => self.webgl_state_mut(id).gpu.bind_program(None),
            Method::Attach
            | Method::Detach
            | Method::Link
            | Method::ProgramParameter
            | Method::ProgramInfo
            | Method::Use => {
                let Some(Resource::Program(_, program)) = self.gl_resource(arg(0), &context) else {
                    self.webgl_error(id, INVALID_OPERATION)?;
                    return Ok(Value::Null);
                };
                if program.borrow().deleted && !current(&program) {
                    self.webgl_error(id, INVALID_VALUE)?;
                    return Ok(Value::Null);
                }
                match method {
                    Method::Attach | Method::Detach => {
                        let Some(Resource::Shader(_, shader)) = self.gl_resource(arg(1), &context)
                        else {
                            return self.webgl_error(id, INVALID_OPERATION);
                        };
                        let stage = shader.borrow().stage;
                        let mut program = program.borrow_mut();
                        let slot = if stage == VERTEX_SHADER {
                            &mut program.vertex
                        } else {
                            &mut program.fragment
                        };
                        if matches!(method, Method::Detach) {
                            if !slot.as_ref().is_some_and(|s| Rc::ptr_eq(s, &shader)) {
                                return self.webgl_error(id, INVALID_OPERATION);
                            }
                            *slot = None;
                            shader.borrow_mut().detach();
                        } else {
                            if slot.is_some() || (!shader.borrow().live()) {
                                return self.webgl_error(id, INVALID_OPERATION);
                            }
                            shader.borrow_mut().attachments += 1;
                            *slot = Some(shader);
                        }
                    }
                    Method::Link => {
                        let mut program = program.borrow_mut();
                        let result = device()
                            .ok_or("Vulkan adapter unavailable".into())
                            .and_then(|device| program.pipeline(device, context.color_mask));
                        program.pipeline = None;
                        program.log.clear();
                        match result {
                            Ok(pipeline) => {
                                program.pipeline = Some(pipeline);
                                program.color_mask = Some(context.color_mask);
                            }
                            Err(log) => program.log = log,
                        }
                    }
                    Method::ProgramParameter => {
                        let name = crate::js::runtime::to_u32(self.as_number(arg(1))?);
                        return Ok(match name {
                            DELETE_STATUS => Value::Boolean(program.borrow().deleted),
                            ATTACHED_SHADERS => {
                                let p = program.borrow();
                                Value::Number(
                                    (usize::from(p.vertex.is_some())
                                        + usize::from(p.fragment.is_some()))
                                        as f64,
                                )
                            }
                            super::LINK_STATUS => {
                                Value::Boolean(program.borrow().pipeline.is_some())
                            }
                            super::ACTIVE_ATTRIBUTES | super::ACTIVE_UNIFORMS => Value::Number(0.0),
                            _ => Value::Null,
                        });
                    }
                    Method::ProgramInfo => {
                        return Ok(Value::String(program.borrow().log.as_str().into()));
                    }
                    Method::Use => {
                        if program.borrow().pipeline.is_none() {
                            return self.webgl_error(id, INVALID_OPERATION);
                        }
                        self.webgl_state_mut(id).gpu.bind_program(Some(program));
                    }
                    _ => unreachable!(),
                }
            }
            Method::DrawArrays => {
                let primitive = crate::js::runtime::to_u32(self.as_number(arg(0))?);
                let first = crate::js::runtime::to_u32(self.as_number(arg(1))?) as i32;
                let count = crate::js::runtime::to_u32(self.as_number(arg(2))?) as i32;
                if primitive != TRIANGLES {
                    return self.webgl_error(id, INVALID_ENUM);
                }
                if first < 0
                    || !(0..=1_000_000).contains(&count)
                    || first.checked_add(count).is_none()
                {
                    return self.webgl_error(id, INVALID_VALUE);
                }
                if count == 0 {
                    return Ok(Value::Undefined);
                }
                let context = self.webgl_state_mut(id).clone();
                let Some(device) = device() else {
                    return self.webgl_error(id, INVALID_OPERATION);
                };
                let Some(program) = &context.gpu.current else {
                    return self.webgl_error(id, INVALID_OPERATION);
                };
                let pipeline = {
                    let mut program = program.borrow_mut();
                    if program.pipeline.is_none() {
                        return self.webgl_error(id, INVALID_OPERATION);
                    }
                    if program.color_mask != Some(context.color_mask) {
                        let Ok(pipeline) = program.pipeline(device, context.color_mask) else {
                            return self.webgl_error(id, INVALID_OPERATION);
                        };
                        program.pipeline = Some(pipeline);
                        program.color_mask = Some(context.color_mask);
                    }
                    program.pipeline.clone().unwrap()
                };
                let targets = match self.gl_draw_targets(&context) {
                    Ok(targets) => targets,
                    Err(error) => return self.webgl_error(id, error),
                };
                // The GLSL backend currently links a single fragment output.
                if targets[1..].iter().any(Option::is_some) {
                    return self.webgl_error(id, INVALID_OPERATION);
                }
                let Some(target) = targets[0] else {
                    return Ok(Value::Undefined);
                };
                if self
                    .webgl_gpu_draw(
                        device,
                        &context,
                        target,
                        &pipeline,
                        first as u32,
                        count as u32,
                    )
                    .is_err()
                {
                    return self.webgl_error(id, INVALID_OPERATION);
                }
            }
        }
        Ok(Value::Undefined)
    }
}

impl Realm {
    fn webgl_gpu_draw(
        &mut self,
        device: &Device,
        context: &Context,
        target: crate::js::runtime::webgl::attachments::Surface,
        pipeline: &wgpu::RenderPipeline,
        first: u32,
        count: u32,
    ) -> RuntimeResult<()> {
        let (width, height) = self.gl_dimensions_for(context, target);
        let [vx, vy, vw, vh] = context.viewport;
        let (x0, y0, x1, y1) = context.clear_bounds(width as usize, height as usize);
        if vw == 0 || vh == 0 || x0 == x1 || y0 == y1 {
            return Ok(());
        }
        if vx < 0
            || vy < 0
            || u64::from(vx as u32) + u64::from(vw as u32) > u64::from(width)
            || u64::from(vy as u32) + u64::from(vh as u32) > u64::from(height)
            || width > 2048
            || height > 2048
        {
            return Err(super::Error::new(
                super::ErrorKind::Range,
                "unsupported draw viewport or surface dimensions",
            )
            .into());
        }
        self.charge((u64::from(width) * u64::from(height) / 8) as usize + 1)?;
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
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        })?;
        let previous = self
            .gl_image(context, target)
            .and_then(|image| image.webgl_rgba.as_ref());
        if let Some(previous) = previous {
            device.checked(|| {
                device.queue.write_texture(
                    texture.as_image_copy(),
                    previous,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: None,
                    },
                    texture.size(),
                )
            })?;
        }
        device.checked(|| {
            let view = texture.create_view(&Default::default());
            let mut encoder = device.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: if previous.is_some() {
                                wgpu::LoadOp::Load
                            } else {
                                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                            },
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_viewport(
                    vx as f32,
                    (height - vy as u32 - vh as u32) as f32,
                    vw as f32,
                    vh as f32,
                    0.0,
                    1.0,
                );
                pass.set_scissor_rect(
                    x0 as u32,
                    height - y1 as u32,
                    (x1 - x0) as u32,
                    (y1 - y0) as u32,
                );
                pass.draw(first..first + count, 0..1);
            }
            device.queue.submit([encoder.finish()]);
        })?;

        let (readback, row) = device.read_texture(&texture)?;
        let Some(image) = self.gl_surface_mut(context, target) else {
            readback.unmap();
            return Err(super::Error::new(
                super::ErrorKind::Range,
                "canvas memory budget exceeded",
            )
            .into());
        };
        let rgba = image
            .webgl_rgba
            .get_or_insert_with(|| vec![0; image.pixels.len()].into());
        let pixels = readback.slice(..).get_mapped_range();
        for ((source, rgba), cairo) in pixels
            .chunks_exact(row as usize)
            .zip(rgba.chunks_exact_mut((width * 4) as usize))
            .zip(image.pixels.chunks_exact_mut((width * 4) as usize))
        {
            rgba.copy_from_slice(&source[..rgba.len()]);
            for (pixel, out) in rgba.chunks_exact(4).zip(cairo.chunks_exact_mut(4)) {
                out.copy_from_slice(&argb(pixel[0], pixel[1], pixel[2], pixel[3]));
            }
        }
        drop(pixels);
        readback.unmap();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::js::{Limits, ScriptPage, Value};

    #[test]
    #[ignore = "requires a working Vulkan adapter"]
    fn glsl_vertex_and_fragment_shaders_draw_into_webgl2_buffer() {
        assert!(super::device().is_some(), "Vulkan adapter unavailable");
        let mut page = ScriptPage::parse(
            r#"<canvas id="target" width="16" height="16"></canvas>"#,
            Limits::default(),
        );
        let result = page.evaluate(r#"
            const canvas = document.getElementById("target");
            const gl = canvas.getContext("webgl2");
            function compile(kind, source) {
                const shader = gl.createShader(kind);
                gl.shaderSource(shader, source);
                gl.compileShader(shader);
                if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw gl.getShaderInfoLog(shader);
                return shader;
            }
            const vertex = compile(gl.VERTEX_SHADER, `#version 300 es
                void main() {
                    vec2 p[3] = vec2[3](vec2(-0.9, -0.9), vec2(0.9, -0.9), vec2(0.0, 0.9));
                    gl_Position = vec4(p[gl_VertexID], 0.0, 1.0);
                }`);
            const fragment = compile(gl.FRAGMENT_SHADER, `#version 300 es
                precision mediump float;
                out vec4 color;
                void main() { color = vec4(0.0, 1.0, 0.0, 1.0); }`);
            const program = gl.createProgram();
            gl.attachShader(program, vertex);
            gl.attachShader(program, fragment);
            gl.linkProgram(program);
            if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw gl.getProgramInfoLog(program);
            gl.useProgram(program);
            gl.deleteShader(vertex);
            gl.deleteProgram(program);
            if (!gl.getProgramParameter(program, gl.DELETE_STATUS) || !gl.isShader(vertex)) throw "pending deletion";
            gl.clearColor(1, 0, 0, 1);
            gl.clear(gl.COLOR_BUFFER_BIT);
            gl.drawArrays(gl.TRIANGLES, 0, 3);
            if (gl.getError() !== gl.NO_ERROR) throw "draw error";
            const out = new Uint8Array(4);
            gl.readPixels(8, 8, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, out);
            const center = Array.from(out).join();
            gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, out);
            const corner = Array.from(out).join();
            const frame = gl.createFramebuffer();
            const texture = gl.createTexture();
            gl.bindTexture(gl.TEXTURE_2D, texture);
            gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, 8, 8);
            gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
            gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
            gl.viewport(0, 0, 8, 8);
            gl.drawBuffers([gl.NONE]);
            gl.drawArrays(gl.TRIANGLES, 0, 3);
            gl.readPixels(4, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, out);
            if (Array.from(out).join() !== "0,0,0,0") throw "disabled output";
            gl.drawBuffers([gl.COLOR_ATTACHMENT0]);
            gl.drawArrays(gl.TRIANGLES, 0, 3);
            gl.readPixels(4, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, out);
            if (Array.from(out).join() !== "0,255,0,255" || gl.getError() !== gl.NO_ERROR) throw "offscreen draw";
            gl.useProgram(null);
            if (gl.isProgram(program) || gl.isShader(vertex) || !gl.isShader(fragment)) throw "released resources";
            center + ":" + corner;
        "#).unwrap();
        assert_eq!(result, Value::String("0,255,0,255:255,0,0,255".into()));
    }
}

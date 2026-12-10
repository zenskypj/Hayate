//! WebGPU compute backed by wgpu's validated Vulkan API.

mod render;

use std::{
    borrow::Cow,
    ops::Range,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use super::{Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};

const MAX_BUFFER_SIZE: u64 = 16 * 1024 * 1024;
const MAX_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
const MAX_DISPATCH: u64 = 4096;
const MAX_LIST: i64 = 32;

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Interface,
    NavigatorGpu,
    CanvasConfigure,
    CanvasUnconfigure,
    CurrentTexture,
    CreateView,
    CreateRenderPipeline,
    BeginRender,
    RenderSetPipeline,
    RenderDraw,
    RenderEnd,
    RequestAdapter,
    PreferredFormat,
    RequestDevice,
    CreateBuffer,
    CreateShader,
    CreatePipeline,
    GetLayout,
    CreateBindGroup,
    CreateEncoder,
    BeginCompute,
    SetPipeline,
    SetBindGroup,
    Dispatch,
    End,
    CopyBuffer,
    Finish,
    Submit,
    WriteBuffer,
    MapAsync,
    MappedRange,
    Unmap,
    DestroyBuffer,
}

#[derive(Clone, Copy)]
#[repr(usize)]
enum Class {
    Gpu,
    Adapter,
    Device,
    Queue,
    Buffer,
    Shader,
    Pipeline,
    Layout,
    BindGroup,
    Encoder,
    Pass,
    Commands,
    Canvas,
    Texture,
    TextureView,
    RenderPipeline,
    RenderPass,
}

const CLASSES: &[(Class, &str, &[(&str, Method, u8)])] = &[
    (
        Class::Gpu,
        "GPU",
        &[
            ("requestAdapter", Method::RequestAdapter, 0),
            ("getPreferredCanvasFormat", Method::PreferredFormat, 0),
        ],
    ),
    (
        Class::Adapter,
        "GPUAdapter",
        &[("requestDevice", Method::RequestDevice, 0)],
    ),
    (
        Class::Device,
        "GPUDevice",
        &[
            ("createBuffer", Method::CreateBuffer, 1),
            ("createShaderModule", Method::CreateShader, 1),
            ("createComputePipeline", Method::CreatePipeline, 1),
            ("createRenderPipeline", Method::CreateRenderPipeline, 1),
            ("createBindGroup", Method::CreateBindGroup, 1),
            ("createCommandEncoder", Method::CreateEncoder, 0),
        ],
    ),
    (
        Class::Queue,
        "GPUQueue",
        &[
            ("submit", Method::Submit, 1),
            ("writeBuffer", Method::WriteBuffer, 3),
        ],
    ),
    (
        Class::Buffer,
        "GPUBuffer",
        &[
            ("mapAsync", Method::MapAsync, 1),
            ("getMappedRange", Method::MappedRange, 0),
            ("unmap", Method::Unmap, 0),
            ("destroy", Method::DestroyBuffer, 0),
        ],
    ),
    (Class::Shader, "GPUShaderModule", &[]),
    (
        Class::Pipeline,
        "GPUComputePipeline",
        &[("getBindGroupLayout", Method::GetLayout, 1)],
    ),
    (Class::Layout, "GPUBindGroupLayout", &[]),
    (Class::BindGroup, "GPUBindGroup", &[]),
    (
        Class::Encoder,
        "GPUCommandEncoder",
        &[
            ("beginComputePass", Method::BeginCompute, 0),
            ("beginRenderPass", Method::BeginRender, 1),
            ("copyBufferToBuffer", Method::CopyBuffer, 5),
            ("finish", Method::Finish, 0),
        ],
    ),
    (
        Class::Pass,
        "GPUComputePassEncoder",
        &[
            ("setPipeline", Method::SetPipeline, 1),
            ("setBindGroup", Method::SetBindGroup, 2),
            ("dispatchWorkgroups", Method::Dispatch, 1),
            ("end", Method::End, 0),
        ],
    ),
    (Class::Commands, "GPUCommandBuffer", &[]),
    (
        Class::Canvas,
        "GPUCanvasContext",
        &[
            ("configure", Method::CanvasConfigure, 1),
            ("unconfigure", Method::CanvasUnconfigure, 0),
            ("getCurrentTexture", Method::CurrentTexture, 0),
        ],
    ),
    (
        Class::Texture,
        "GPUTexture",
        &[("createView", Method::CreateView, 0)],
    ),
    (Class::TextureView, "GPUTextureView", &[]),
    (Class::RenderPipeline, "GPURenderPipeline", &[]),
    (
        Class::RenderPass,
        "GPURenderPassEncoder",
        &[
            ("setPipeline", Method::RenderSetPipeline, 1),
            ("draw", Method::RenderDraw, 1),
            ("end", Method::RenderEnd, 0),
        ],
    ),
];

#[derive(Default)]
pub(super) struct State {
    prototypes: [Option<ObjectId>; CLASSES.len()],
    allocated: u64,
    device_requests: u8,
    interface: Option<ObjectId>,
    frames: Arc<std::sync::atomic::AtomicU64>,
}

impl State {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for id in self
            .prototypes
            .iter()
            .flatten()
            .chain(self.interface.iter())
        {
            mark.object(*id);
        }
    }
}

#[derive(Debug)]
pub(super) struct Device {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
}

#[derive(Debug)]
struct Buffer {
    raw: wgpu::Buffer,
    mapping: Option<Range<u64>>,
    ranges: Vec<(Range<u64>, ObjectId)>,
    destroyed: bool,
}

#[derive(Debug)]
enum Resource {
    Gpu,
    Adapter(Option<wgpu::Adapter>),
    Device,
    Queue,
    Buffer(Buffer),
    Shader(wgpu::ShaderModule),
    Pipeline(wgpu::ComputePipeline),
    Layout(wgpu::BindGroupLayout),
    BindGroup(wgpu::BindGroup),
    Encoder(
        Option<wgpu::CommandEncoder>,
        Arc<AtomicBool>,
        Vec<Arc<render::Frame>>,
    ),
    Pass(Option<wgpu::ComputePass<'static>>, Arc<AtomicBool>),
    Commands(Option<wgpu::CommandBuffer>, Vec<Arc<render::Frame>>),
    Canvas(render::Canvas),
    Texture(Arc<render::Frame>),
    TextureView(wgpu::TextureView, Arc<render::Frame>),
    RenderPipeline(wgpu::RenderPipeline),
    RenderPass(Option<wgpu::RenderPass<'static>>, Arc<AtomicBool>),
}

#[derive(Debug)]
pub(super) struct Object {
    device: Option<Arc<Device>>,
    resource: Resource,
}

impl Object {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        match &self.resource {
            Resource::Buffer(buffer) => {
                for (_, id) in &buffer.ranges {
                    mark.object(*id);
                }
            }
            Resource::Canvas(canvas) => canvas.trace(mark),
            _ => {}
        }
    }
}

impl Device {
    pub(super) fn checked<T>(&self, action: impl FnOnce() -> T) -> RuntimeResult<T> {
        let oom = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let output = action();
        let errors = [validation.pop(), internal.pop(), oom.pop()];
        for error in errors {
            if let Some(error) = pollster::block_on(error) {
                return Err(invalid(error.to_string()).into());
            }
        }
        Ok(output)
    }

    pub(super) fn wait(&self) -> Result<(), String> {
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(2)),
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Type, message.into())
}

pub(super) fn instance() -> &'static wgpu::Instance {
    static INSTANCE: OnceLock<wgpu::Instance> = OnceLock::new();
    INSTANCE.get_or_init(|| {
        wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            flags: wgpu::InstanceFlags::empty(),
            ..Default::default()
        })
    })
}

impl Realm {
    pub(super) fn webgpu_secure(&self) -> bool {
        self.dom.as_ref().is_some_and(|dom| {
            let url = &dom.location;
            url.scheme() == "https"
                || (url.scheme() == "http"
                    && match url.host() {
                        Some(url::Host::Domain(host)) => {
                            host == "localhost" || host.ends_with(".localhost")
                        }
                        Some(url::Host::Ipv4(host)) => host.is_loopback(),
                        Some(url::Host::Ipv6(host)) => host.is_loopback(),
                        None => false,
                    })
        })
    }

    pub(super) fn install_webgpu(&mut self, navigator: ObjectId) {
        for &(class, name, methods) in CLASSES {
            let prototype = self.builtin(ObjectKind::Ordinary);
            let constructor = self.function_builtin(name, 0, Native::Gpu(Method::Interface));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
            for &(name, method, length) in methods {
                let function = self.function_builtin(name, length, Native::Gpu(method));
                self.install_builtin_method(prototype, name, function);
            }
            self.gpu.prototypes[class as usize] = Some(prototype);
        }
        let gpu = self.builtin(ObjectKind::Gpu(Box::new(Object {
            device: None,
            resource: Resource::Gpu,
        })));
        self.objects[gpu.0].prototype = self.gpu.prototypes[Class::Gpu as usize];
        self.gpu.interface = Some(gpu);
        let getter = self.function_builtin("get gpu", 0, Native::Gpu(Method::NavigatorGpu));
        self.objects[navigator.0].descriptors.insert(
            "gpu".into(),
            super::properties::Attributes::getter(Value::Object(getter)),
        );
        for (name, constants) in [
            (
                "GPUBufferUsage",
                &[
                    ("MAP_READ", 1),
                    ("MAP_WRITE", 2),
                    ("COPY_SRC", 4),
                    ("COPY_DST", 8),
                    ("INDEX", 16),
                    ("VERTEX", 32),
                    ("UNIFORM", 64),
                    ("STORAGE", 128),
                    ("INDIRECT", 256),
                    ("QUERY_RESOLVE", 512),
                ][..],
            ),
            ("GPUMapMode", &[("READ", 1), ("WRITE", 2)][..]),
            (
                "GPUTextureUsage",
                &[
                    ("COPY_SRC", 1),
                    ("COPY_DST", 2),
                    ("TEXTURE_BINDING", 4),
                    ("STORAGE_BINDING", 8),
                    ("RENDER_ATTACHMENT", 16),
                ][..],
            ),
        ] {
            let object = self.builtin(ObjectKind::Ordinary);
            for &(name, value) in constants {
                self.objects[object.0]
                    .properties
                    .insert(name.into(), Value::Number(value as f64));
                self.objects[object.0].descriptors.insert(
                    name.into(),
                    super::properties::Attributes::data(false, true, false),
                );
            }
            self.define_global(name, object);
        }
    }

    fn gpu_new(
        &mut self,
        class: Class,
        device: Option<Arc<Device>>,
        resource: Resource,
    ) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::Gpu(Box::new(Object { device, resource })))?;
        self.objects[id.0].prototype = self.gpu.prototypes[class as usize];
        Ok(id)
    }

    fn gpu_ref(&self, value: &Value) -> Result<&Object, Error> {
        if let Value::Object(id) = value
            && let ObjectKind::Gpu(object) = &self.objects[id.0].kind
        {
            return Ok(object);
        }
        Err(invalid("WebGPU object required"))
    }

    fn gpu_mut(&mut self, id: ObjectId) -> &mut Object {
        let ObjectKind::Gpu(object) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        object
    }

    fn gpu_same_device<'a>(
        &'a self,
        owner: &Arc<Device>,
        value: &Value,
    ) -> Result<&'a Resource, Error> {
        let object = self.gpu_ref(value)?;
        if object
            .device
            .as_ref()
            .is_some_and(|device| Arc::ptr_eq(owner, device))
        {
            return Ok(&object.resource);
        }
        Err(invalid("WebGPU objects belong to different devices"))
    }

    fn gpu_number(&mut self, value: Value) -> RuntimeResult<u64> {
        let value = self.as_number(value)?;
        if !(0.0..=9_007_199_254_740_991.0).contains(&value) || value.fract() != 0.0 {
            return Err(invalid("WebGPU requires a non-negative integer").into());
        }
        Ok(value as u64)
    }

    fn gpu_u32(&mut self, value: Value) -> RuntimeResult<u32> {
        u32::try_from(self.gpu_number(value)?)
            .map_err(|_| invalid("WebGPU integer out of range").into())
    }

    fn gpu_field(&mut self, object: &Value, name: &str) -> RuntimeResult<Value> {
        if !matches!(object, Value::Object(_)) {
            return Err(invalid("WebGPU descriptor required").into());
        }
        self.read_property(object, &name.into())
    }

    fn gpu_sequence(&mut self, value: Value) -> RuntimeResult<Vec<Value>> {
        let Value::Object(id) = value else {
            return Err(invalid("WebGPU sequence required").into());
        };
        let length = self.array_like_length(id)?;
        if length > MAX_LIST {
            return Err(invalid("WebGPU sequence exceeds the implementation limit").into());
        }
        (0..length)
            .map(|index| self.read_property(&Value::Object(id), &index.to_string().as_str().into()))
            .collect()
    }

    fn gpu_promise(&mut self, result: Result<Value, String>) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        match result {
            Ok(value) => self.settle(promise, value, false),
            Err(error) => {
                let exception =
                    self.dom_exception("OperationError".into(), error.as_str().into())?;
                self.settle(promise, exception, true);
            }
        }
        Ok(Value::Object(promise))
    }

    pub(super) fn webgpu_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::NavigatorGpu) {
            return Ok(if self.webgpu_secure() {
                self.gpu.interface.map_or(Value::Undefined, Value::Object)
            } else {
                Value::Undefined
            });
        }
        if matches!(method, Method::Interface) {
            return Err(invalid("Illegal constructor").into());
        }
        let Value::Object(id) = receiver else {
            return Err(invalid("WebGPU receiver required").into());
        };
        if matches!(
            method,
            Method::CanvasConfigure
                | Method::CanvasUnconfigure
                | Method::CurrentTexture
                | Method::CreateView
                | Method::CreateRenderPipeline
                | Method::BeginRender
                | Method::RenderSetPipeline
                | Method::RenderDraw
                | Method::RenderEnd
        ) {
            self.gpu_ref(&receiver)?;
            return self.webgpu_render(method, id, arguments);
        }
        let object = self.gpu_ref(&receiver)?;
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::PreferredFormat if matches!(object.resource, Resource::Gpu) => {
                return Ok(Value::String("bgra8unorm".into()));
            }
            Method::RequestAdapter if matches!(object.resource, Resource::Gpu) => {
                if !self.webgpu_secure() {
                    return self.gpu_promise(Ok(Value::Null));
                }
                let fallback = if matches!(arg(0), Value::Object(_)) {
                    self.gpu_field(&arg(0), "forceFallbackAdapter")?.truthy()
                } else {
                    false
                };
                let result =
                    pollster::block_on(instance().request_adapter(&wgpu::RequestAdapterOptions {
                        force_fallback_adapter: fallback,
                        ..Default::default()
                    }));
                let value = match result {
                    Ok(adapter) => Value::Object(self.gpu_new(
                        Class::Adapter,
                        None,
                        Resource::Adapter(Some(adapter)),
                    )?),
                    Err(_) => Value::Null,
                };
                return self.gpu_promise(Ok(value));
            }
            Method::RequestDevice if matches!(object.resource, Resource::Adapter(_)) => {
                return self.gpu_request_device(id, arg(0));
            }
            _ => {}
        }
        let device = object
            .device
            .clone()
            .ok_or_else(|| invalid("WebGPU device resource required"))?;

        let result = match method {
            Method::CreateBuffer => {
                self.require_gpu_resource(id, |r| matches!(r, Resource::Device))?;
                let desc = arg(0);
                let size = self.gpu_field(&desc, "size")?;
                let size = self.gpu_number(size)?;
                let usage = self.gpu_field(&desc, "usage")?;
                let usage = wgpu::BufferUsages::from_bits(self.gpu_u32(usage)?)
                    .ok_or_else(|| invalid("invalid GPUBufferUsage"))?;
                if self.gpu_field(&desc, "mappedAtCreation")?.truthy() {
                    return Err(
                        invalid("mappedAtCreation is unsupported; use queue.writeBuffer").into(),
                    );
                }
                if size > MAX_BUFFER_SIZE || self.gpu.allocated + size > MAX_BUFFER_BYTES {
                    return Err(invalid("WebGPU buffer budget exceeded").into());
                }
                let raw = device.checked(|| {
                    device.device.create_buffer(&wgpu::BufferDescriptor {
                        label: None,
                        size,
                        usage,
                        mapped_at_creation: false,
                    })
                })?;
                self.gpu.allocated += size;
                let id = self.gpu_new(
                    Class::Buffer,
                    Some(device),
                    Resource::Buffer(Buffer {
                        raw,
                        mapping: None,
                        ranges: Vec::new(),
                        destroyed: false,
                    }),
                )?;
                self.set_property(id, "size".into(), Value::Number(size as f64))?;
                self.set_property(id, "usage".into(), Value::Number(f64::from(usage.bits())))?;
                return Ok(Value::Object(id));
            }
            Method::CreateShader => {
                self.require_gpu_resource(id, |r| matches!(r, Resource::Device))?;
                let code = self.gpu_field(&arg(0), "code")?;
                let code = self.as_string(code)?.to_string_lossy();
                if code.len() > 64 * 1024 {
                    return Err(invalid("WGSL source exceeds the implementation limit").into());
                }
                let module = device.checked(|| {
                    device
                        .device
                        .create_shader_module(wgpu::ShaderModuleDescriptor {
                            label: None,
                            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(&code)),
                        })
                })?;
                (Class::Shader, Resource::Shader(module))
            }
            Method::CreatePipeline => {
                self.require_gpu_resource(id, |r| matches!(r, Resource::Device))?;
                let layout = self.gpu_field(&arg(0), "layout")?;
                if layout != Value::String("auto".into()) {
                    return Err(
                        invalid("only automatic WebGPU pipeline layouts are supported").into(),
                    );
                }
                let compute = self.gpu_field(&arg(0), "compute")?;
                let module = self.gpu_field(&compute, "module")?;
                let entry = self.gpu_field(&compute, "entryPoint")?;
                let entry = if entry == Value::Undefined {
                    None
                } else {
                    Some(self.as_string(entry)?.to_string_lossy())
                };
                let Resource::Shader(module) = self.gpu_same_device(&device, &module)? else {
                    return Err(invalid("GPUShaderModule required").into());
                };
                let pipeline = device.checked(|| {
                    device
                        .device
                        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                            label: None,
                            layout: None,
                            module,
                            entry_point: entry.as_deref(),
                            compilation_options: Default::default(),
                            cache: None,
                        })
                })?;
                (Class::Pipeline, Resource::Pipeline(pipeline))
            }
            Method::GetLayout => {
                let index = self.gpu_u32(arg(0))?;
                let Resource::Pipeline(pipeline) = &self.gpu_ref(&receiver)?.resource else {
                    return Err(invalid("GPUComputePipeline required").into());
                };
                let layout = device.checked(|| pipeline.get_bind_group_layout(index))?;
                (Class::Layout, Resource::Layout(layout))
            }
            Method::CreateBindGroup => {
                self.require_gpu_resource(id, |r| matches!(r, Resource::Device))?;
                let group = self.gpu_create_bind_group(&device, arg(0))?;
                (Class::BindGroup, Resource::BindGroup(group))
            }
            Method::CreateEncoder => {
                self.require_gpu_resource(id, |r| matches!(r, Resource::Device))?;
                let encoder = device.device.create_command_encoder(&Default::default());
                (
                    Class::Encoder,
                    Resource::Encoder(Some(encoder), Arc::default(), vec![]),
                )
            }
            Method::BeginCompute => {
                let (encoder, active) = self.gpu_encoder(id)?;
                let pass = device
                    .checked(|| encoder.begin_compute_pass(&Default::default()))?
                    .forget_lifetime();
                active.store(true, Ordering::Relaxed);
                (Class::Pass, Resource::Pass(Some(pass), active.clone()))
            }
            Method::Finish => {
                self.gpu_encoder(id)?;
                let Resource::Encoder(encoder, _, frames) = &mut self.gpu_mut(id).resource else {
                    unreachable!()
                };
                let encoder = encoder.take().unwrap();
                let commands = device.checked(|| encoder.finish())?;
                (
                    Class::Commands,
                    Resource::Commands(Some(commands), std::mem::take(frames)),
                )
            }
            _ => return self.webgpu_command(method, id, device, arguments),
        };
        self.gpu_new(result.0, Some(device), result.1)
            .map(Value::Object)
    }

    fn require_gpu_resource(
        &self,
        id: ObjectId,
        predicate: impl FnOnce(&Resource) -> bool,
    ) -> RuntimeResult<()> {
        let object = self.gpu_ref(&Value::Object(id))?;
        if predicate(&object.resource) {
            Ok(())
        } else {
            Err(invalid("incorrect WebGPU receiver").into())
        }
    }

    fn gpu_request_device(&mut self, id: ObjectId, desc: Value) -> RuntimeResult<Value> {
        if matches!(desc, Value::Object(_)) {
            let features = self.gpu_field(&desc, "requiredFeatures")?;
            if features != Value::Undefined && !self.gpu_sequence(features)?.is_empty() {
                return self.gpu_promise(Err("optional WebGPU features are unsupported".into()));
            }
            if self.gpu_field(&desc, "requiredLimits")? != Value::Undefined {
                return self.gpu_promise(Err("custom WebGPU limits are unsupported".into()));
            }
        }
        if self.gpu.device_requests >= 4 {
            return self.gpu_promise(Err("WebGPU device budget exceeded".into()));
        }
        let Resource::Adapter(adapter) = &mut self.gpu_mut(id).resource else {
            unreachable!()
        };
        let Some(adapter) = adapter.take() else {
            return self.gpu_promise(Err("GPUAdapter already used".into()));
        };
        self.gpu.device_requests += 1;
        let limits = wgpu::Limits {
            max_buffer_size: MAX_BUFFER_SIZE,
            ..wgpu::Limits::downlevel_defaults()
        };
        let result = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }));
        let (device, queue) = match result {
            Ok(pair) => pair,
            Err(error) => return self.gpu_promise(Err(error.to_string())),
        };
        device.on_uncaptured_error(Arc::new(|error| eprintln!("Hayate WebGPU: {error}")));
        let shared = Arc::new(Device { device, queue });
        let queue = self.gpu_new(Class::Queue, Some(shared.clone()), Resource::Queue)?;
        let id = self.gpu_new(Class::Device, Some(shared), Resource::Device)?;
        self.set_property(id, "queue".into(), Value::Object(queue))?;
        self.gpu_promise(Ok(Value::Object(id)))
    }

    fn gpu_create_bind_group(
        &mut self,
        device: &Arc<Device>,
        desc: Value,
    ) -> RuntimeResult<wgpu::BindGroup> {
        let layout = self.gpu_field(&desc, "layout")?;
        let entries = self.gpu_field(&desc, "entries")?;
        let entries = self.gpu_sequence(entries)?;
        let mut buffers = Vec::with_capacity(entries.len());
        for entry in entries {
            let binding = self.gpu_field(&entry, "binding")?;
            let binding = self.gpu_u32(binding)?;
            let resource = self.gpu_field(&entry, "resource")?;
            let buffer = self.gpu_field(&resource, "buffer")?;
            let offset = self.gpu_field(&resource, "offset")?;
            let offset = if offset == Value::Undefined {
                0
            } else {
                self.gpu_number(offset)?
            };
            let size = self.gpu_field(&resource, "size")?;
            let size = if size == Value::Undefined {
                None
            } else {
                Some(
                    std::num::NonZeroU64::new(self.gpu_number(size)?)
                        .ok_or_else(|| invalid("binding size must be positive"))?,
                )
            };
            let Resource::Buffer(buffer) = self.gpu_same_device(device, &buffer)? else {
                return Err(invalid("GPUBuffer required").into());
            };
            buffers.push((binding, buffer.raw.clone(), offset, size));
        }
        let Resource::Layout(layout) = self.gpu_same_device(device, &layout)? else {
            return Err(invalid("GPUBindGroupLayout required").into());
        };
        let entries = buffers
            .iter()
            .map(|(binding, buffer, offset, size)| wgpu::BindGroupEntry {
                binding: *binding,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: *offset,
                    size: *size,
                }),
            })
            .collect::<Vec<_>>();
        device.checked(|| {
            device.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &entries,
            })
        })
    }

    fn gpu_encoder(
        &mut self,
        id: ObjectId,
    ) -> RuntimeResult<(&mut wgpu::CommandEncoder, &Arc<AtomicBool>)> {
        if let Resource::Encoder(Some(encoder), active, _) = &mut self.gpu_mut(id).resource
            && !active.load(Ordering::Relaxed)
        {
            return Ok((encoder, active));
        }
        Err(invalid("GPUCommandEncoder is not available").into())
    }

    fn gpu_pass(&mut self, id: ObjectId) -> RuntimeResult<&mut wgpu::ComputePass<'static>> {
        if let Resource::Pass(Some(pass), _) = &mut self.gpu_mut(id).resource {
            return Ok(pass);
        }
        Err(invalid("GPUComputePassEncoder is not available").into())
    }
}

impl Realm {
    fn webgpu_command(
        &mut self,
        method: Method,
        id: ObjectId,
        device: Arc<Device>,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::SetPipeline => {
                let value = arg(0);
                let Resource::Pipeline(pipeline) = self.gpu_same_device(&device, &value)? else {
                    return Err(invalid("GPUComputePipeline required").into());
                };
                let pipeline = pipeline.clone();
                let pass = self.gpu_pass(id)?;
                device.checked(|| pass.set_pipeline(&pipeline))?;
            }
            Method::SetBindGroup => {
                let index = self.gpu_u32(arg(0))?;
                let value = arg(1);
                let offsets = if arg(2) == Value::Undefined {
                    vec![]
                } else {
                    self.gpu_sequence(arg(2))?
                };
                let offsets = offsets
                    .into_iter()
                    .map(|offset| self.gpu_u32(offset))
                    .collect::<RuntimeResult<Vec<_>>>()?;
                let group = if value == Value::Null {
                    None
                } else {
                    let Resource::BindGroup(group) = self.gpu_same_device(&device, &value)? else {
                        return Err(invalid("GPUBindGroup required").into());
                    };
                    Some(group.clone())
                };
                let pass = self.gpu_pass(id)?;
                device.checked(|| pass.set_bind_group(index, group.as_ref(), &offsets))?;
            }
            Method::Dispatch => {
                let x = self.gpu_u32(arg(0))?;
                let y = if arg(1) == Value::Undefined {
                    1
                } else {
                    self.gpu_u32(arg(1))?
                };
                let z = if arg(2) == Value::Undefined {
                    1
                } else {
                    self.gpu_u32(arg(2))?
                };
                if [x, y, z]
                    .into_iter()
                    .any(|size| u64::from(size) > MAX_DISPATCH)
                    || u64::from(x) * u64::from(y) * u64::from(z) > MAX_DISPATCH
                {
                    return Err(invalid("compute dispatch exceeds the implementation limit").into());
                }
                let pass = self.gpu_pass(id)?;
                device.checked(|| pass.dispatch_workgroups(x, y, z))?;
            }
            Method::End => {
                let Resource::Pass(pass, active) = &mut self.gpu_mut(id).resource else {
                    return Err(invalid("GPUComputePassEncoder required").into());
                };
                let pass = pass
                    .take()
                    .ok_or_else(|| invalid("compute pass already ended"))?;
                let result = device.checked(|| drop(pass));
                active.store(false, Ordering::Relaxed);
                result?;
            }
            Method::CopyBuffer => {
                let source_offset = self.gpu_number(arg(1))?;
                let destination_offset = self.gpu_number(arg(3))?;
                let source = self.gpu_buffer_raw(&device, &arg(0))?;
                let destination = self.gpu_buffer_raw(&device, &arg(2))?;
                let size = if arg(4) == Value::Undefined {
                    None
                } else {
                    Some(self.gpu_number(arg(4))?)
                };
                let (encoder, _) = self.gpu_encoder(id)?;
                device.checked(|| {
                    encoder.copy_buffer_to_buffer(
                        &source,
                        source_offset,
                        &destination,
                        destination_offset,
                        size,
                    )
                })?;
            }
            Method::Submit => {
                self.require_gpu_resource(id, |r| matches!(r, Resource::Queue))?;
                let sequence = self.gpu_sequence(arg(0))?;
                let mut ids = Vec::with_capacity(sequence.len());
                for item in sequence {
                    let Resource::Commands(Some(_), _) = self.gpu_same_device(&device, &item)?
                    else {
                        return Err(
                            invalid("GPUCommandBuffer already submitted or unavailable").into()
                        );
                    };
                    let Value::Object(item) = item else {
                        unreachable!()
                    };
                    if ids.contains(&item) {
                        return Err(invalid("duplicate GPUCommandBuffer").into());
                    }
                    ids.push(item);
                }
                let mut commands = Vec::with_capacity(ids.len());
                let mut frames = Vec::new();
                for item in ids {
                    let Resource::Commands(command, recorded_frames) =
                        &mut self.gpu_mut(item).resource
                    else {
                        unreachable!()
                    };
                    commands.push(command.take().unwrap());
                    for frame in std::mem::take(recorded_frames) {
                        if !frames.iter().any(|previous| Arc::ptr_eq(previous, &frame)) {
                            frames.push(frame);
                        }
                    }
                }
                device.checked(|| device.queue.submit(commands))?;
                self.present_gpu_frames(&device, frames)?;
            }
            Method::WriteBuffer => {
                self.require_gpu_resource(id, |r| matches!(r, Resource::Queue))?;
                let offset = self.gpu_number(arg(1))?;
                let element_offset = if arg(3) == Value::Undefined {
                    0
                } else {
                    self.gpu_number(arg(3))?
                };
                let size = if arg(4) == Value::Undefined {
                    None
                } else {
                    Some(self.gpu_number(arg(4))?)
                };
                let Value::Object(data) = arg(2) else {
                    return Err(invalid("BufferSource required").into());
                };
                let bytes = self
                    .buffer_source(data)
                    .ok_or_else(|| invalid("attached BufferSource required"))?;
                let unit = match self.objects[data.0].kind {
                    ObjectKind::TypedArray(view) => view.element.size() as u64,
                    _ => 1,
                };
                let start = element_offset * unit;
                let end = size.map_or(bytes.len() as u64, |size| start + size * unit);
                let bytes = bytes
                    .get(start as usize..end as usize)
                    .ok_or_else(|| invalid("writeBuffer data range is out of bounds"))?;
                let target = self.gpu_buffer_raw(&device, &arg(0))?;
                device.checked(|| device.queue.write_buffer(&target, offset, bytes))?;
            }
            Method::MapAsync => return self.gpu_map_async(id, &device, arg(0), arg(1), arg(2)),
            Method::MappedRange => return self.gpu_mapped_range(id, arg(0), arg(1)),
            Method::Unmap | Method::DestroyBuffer => {
                let Resource::Buffer(buffer) = &mut self.gpu_mut(id).resource else {
                    return Err(invalid("GPUBuffer required").into());
                };
                if buffer.mapping.take().is_some() {
                    buffer.raw.unmap();
                }
                if matches!(method, Method::DestroyBuffer) && !buffer.destroyed {
                    buffer.raw.destroy();
                    buffer.destroyed = true;
                }
                let ranges = std::mem::take(&mut buffer.ranges);
                for (_, range) in ranges {
                    self.objects[range.0].kind = ObjectKind::DetachedArrayBuffer;
                }
            }
            _ => return Err(invalid("incorrect WebGPU receiver").into()),
        }
        Ok(Value::Undefined)
    }

    fn gpu_buffer_raw(&self, device: &Arc<Device>, value: &Value) -> Result<wgpu::Buffer, Error> {
        match self.gpu_same_device(device, value)? {
            Resource::Buffer(buffer) if !buffer.destroyed => Ok(buffer.raw.clone()),
            _ => Err(invalid("active GPUBuffer required")),
        }
    }

    fn gpu_map_async(
        &mut self,
        id: ObjectId,
        device: &Device,
        mode: Value,
        offset: Value,
        size: Value,
    ) -> RuntimeResult<Value> {
        let mode = self.gpu_u32(mode)?;
        let offset = if offset == Value::Undefined {
            0
        } else {
            self.gpu_number(offset)?
        };
        let size = if size == Value::Undefined {
            None
        } else {
            Some(self.gpu_number(size)?)
        };
        let Resource::Buffer(buffer) = &self.gpu_ref(&Value::Object(id))?.resource else {
            return Err(invalid("GPUBuffer required").into());
        };
        let end = size.map_or(buffer.raw.size(), |size| offset + size);
        if mode != 1
            || !buffer.raw.usage().contains(wgpu::BufferUsages::MAP_READ)
            || buffer.destroyed
            || buffer.mapping.is_some()
            || offset >= end
            || end > buffer.raw.size()
            || offset % 8 != 0
            || (end - offset) % 4 != 0
        {
            return self.gpu_promise(Err("invalid or unsupported read mapping".into()));
        }
        let raw = buffer.raw.clone();
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        raw.slice(offset..end)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = send.send(result);
            });
        let result = device.wait().and_then(|()| {
            receive
                .try_recv()
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())
        });
        if let Err(error) = result {
            raw.unmap();
            return self.gpu_promise(Err(error));
        }
        let Resource::Buffer(buffer) = &mut self.gpu_mut(id).resource else {
            unreachable!()
        };
        buffer.mapping = Some(offset..end);
        self.gpu_promise(Ok(Value::Undefined))
    }

    fn gpu_mapped_range(
        &mut self,
        id: ObjectId,
        offset: Value,
        size: Value,
    ) -> RuntimeResult<Value> {
        let offset = if offset == Value::Undefined {
            0
        } else {
            self.gpu_number(offset)?
        };
        let size = if size == Value::Undefined {
            None
        } else {
            Some(self.gpu_number(size)?)
        };
        let Resource::Buffer(buffer) = &self.gpu_ref(&Value::Object(id))?.resource else {
            return Err(invalid("GPUBuffer required").into());
        };
        let end = size.map_or(buffer.raw.size(), |size| offset + size);
        if !buffer
            .mapping
            .as_ref()
            .is_some_and(|range| offset >= range.start && end <= range.end)
            || offset >= end
            || offset % 8 != 0
            || (end - offset) % 4 != 0
            || buffer
                .ranges
                .iter()
                .any(|(range, _)| range.start < end && offset < range.end)
        {
            return Err(invalid("invalid or overlapping mapped buffer range").into());
        }
        self.charge((end - offset) as usize / 8 + 1)?;
        let Resource::Buffer(buffer) = &self.gpu_ref(&Value::Object(id))?.resource else {
            unreachable!()
        };
        let data = buffer.raw.slice(offset..end).get_mapped_range().to_vec();
        let array = self.array_buffer(data)?;
        let Resource::Buffer(buffer) = &mut self.gpu_mut(id).resource else {
            unreachable!()
        };
        buffer.ranges.push((offset..end, array));
        Ok(Value::Object(array))
    }
}

#[cfg(test)]
mod tests {
    use crate::js::{Limits, ScriptPage, Value};

    #[test]
    #[ignore = "requires a working Vulkan adapter"]
    fn wgsl_compute_writes_and_reads_back_gpu_buffer() {
        let mut page = ScriptPage::parse("<p>WebGPU test</p>", Limits::default());
        page.set_location(&url::Url::parse("https://example.test/").unwrap());
        page.evaluate(r#"
            var result = "";
            (async () => {
                const adapter = await navigator.gpu.requestAdapter();
                if (!(adapter instanceof GPUAdapter)) throw "no Vulkan adapter";
                const device = await adapter.requestDevice();
                const shader = device.createShaderModule({code:
                    `@group(0) @binding(0) var<storage, read_write> values: array<u32>;
                      @compute @workgroup_size(1)
                      fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                          values[id.x] = values[id.x] * 3u + id.x;
                      }`});
                const pipeline = device.createComputePipeline({layout: "auto", compute: {module: shader, entryPoint: "main"}});
                const access = GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST;
                const storage = device.createBuffer({size: 16, usage: access});
                const readback = device.createBuffer({size: 16, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST});
                const upload = new Uint32Array([98, 2, 4, 6, 8, 99]);
                device.queue.writeBuffer(storage, 0, upload, 1, 4);
                const group = device.createBindGroup({layout: pipeline.getBindGroupLayout(0),
                    entries: [{binding: 0, resource: {buffer: storage}}]});
                const encoder = device.createCommandEncoder();
                const pass = encoder.beginComputePass();
                pass.setPipeline(pipeline);
                pass.setBindGroup(0, group);
                pass.dispatchWorkgroups(4);
                pass.end();
                encoder.copyBufferToBuffer(storage, 0, readback, 0, 16);
                const commands = encoder.finish();
                device.queue.submit([commands]);
                await readback.mapAsync(GPUMapMode.READ);
                const bytes = readback.getMappedRange();
                result = Array.from(new Uint32Array(bytes)).join();
                readback.unmap();
                result += ":" + bytes.byteLength;
                try { device.queue.submit([commands]); } catch (error) { result += ":validated"; }
            })().catch(error => { result = "failed: " + error; });
        "#).unwrap();
        assert_eq!(
            page.evaluate("result").unwrap(),
            Value::String("6,13,20,27:0:validated".into())
        );
    }
    #[test]
    #[ignore = "requires a working Vulkan adapter"]
    fn wgsl_render_pipeline_presents_a_triangle_to_canvas() {
        let mut page = ScriptPage::parse(
            r#"<canvas id="gpu" width="16" height="16"></canvas>
            <canvas id="cpu" width="16" height="16"></canvas>"#,
            Limits::default(),
        );
        page.set_location(&url::Url::parse("https://example.test/").unwrap());
        page.evaluate(r#"
            var result = "";
            (async () => {
                const adapter = await navigator.gpu.requestAdapter();
                const device = await adapter.requestDevice();
                const canvas = document.getElementById("gpu");
                const context = canvas.getContext("webgpu");
                if (context !== canvas.getContext("webgpu") || canvas.getContext("2d") !== null)
                    throw "context identity";
                const format = navigator.gpu.getPreferredCanvasFormat();
                context.configure({device, format});
                const shader = device.createShaderModule({code:
                    `@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                        let p = array<vec2<f32>, 3>(vec2<f32>(-0.9, -0.9),
                            vec2<f32>(0.9, -0.9), vec2<f32>(0.0, 0.9));
                        return vec4<f32>(p[i], 0.0, 1.0);
                    }
                    @fragment fn fragment() -> @location(0) vec4<f32> {
                        return vec4<f32>(0.0, 1.0, 0.0, 1.0);
                    }`});
                const pipeline = device.createRenderPipeline({layout: "auto",
                    vertex: {module: shader, entryPoint: "vertex"},
                    fragment: {module: shader, entryPoint: "fragment", targets: [{format}]}});
                const encoder = device.createCommandEncoder();
                const texture = context.getCurrentTexture();
                if (texture !== context.getCurrentTexture()) throw "texture identity";
                const pass = encoder.beginRenderPass({colorAttachments: [{view: texture.createView(),
                    loadOp: "clear", storeOp: "store", clearValue: [1, 0, 0, 1]}]});
                pass.setPipeline(pipeline);
                pass.draw(3);
                pass.end();
                device.queue.submit([encoder.finish()]);
                if (texture === context.getCurrentTexture()) throw "expired texture";
                const cpu = document.getElementById("cpu").getContext("2d");
                cpu.drawImage(canvas, 0, 0);
                result = Array.from(cpu.getImageData(8, 8, 1, 1).data).join();
                result += ":" + Array.from(cpu.getImageData(0, 0, 1, 1).data).join();
            })().catch(error => { result = "failed: " + error; });
        "#).unwrap();
        assert_eq!(
            page.evaluate("result").unwrap(),
            Value::String("0,255,0,255:255,0,0,255".into())
        );
    }
}

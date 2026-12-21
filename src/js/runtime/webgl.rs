//! WebGL color buffers and the validated GLSL drawing path.
pub(super) mod attachments;
#[cfg(any(target_os = "linux", windows))]
pub(super) mod gpu;

use crate::{html::canvas::dimension, resources::argb};

use super::{
    Error, ErrorKind, Native, NodeId, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Interface,
    GetParameter,
    GetExtension,
    GetSupportedExtensions,
    GetContextAttributes,
    GetShaderPrecisionFormat,
    GetShaderParameter,
    GetProgramParameter,
    GetAttribLocation,
    GetUniformLocation,
    GetError,
    Target(attachments::Method),
    GetInfoLog,
    GetActiveInfo,
    IsContextLost,
    ReadPixels,
    Clear,
    ClearColor,
    ColorMask,
    Scissor,
    Viewport,
    PixelStore,
    Enable,
    Disable,
    IsEnabled,
    DrawingBufferWidth,
    DrawingBufferHeight,
    Canvas,
    Create,
    #[cfg(any(target_os = "linux", windows))]
    Gpu(gpu::Method),
    Noop,
}

pub(super) struct Prototypes {
    pub(super) webgl: ObjectId,
    pub(super) webgl2: ObjectId,
    pub(super) targets: attachments::Prototypes,
}

const COLOR_BUFFER_BIT: u32 = 0x4000;
const DEPTH_BUFFER_BIT: u32 = 0x0100;
const STENCIL_BUFFER_BIT: u32 = 0x0400;
const SCISSOR_TEST: u32 = 0x0c11;
const PACK_ALIGNMENT: u32 = 0x0d05;
const COLOR_WRITEMASK: u32 = 0x0c23;
const INVALID_ENUM: u32 = 0x0500;
const INVALID_VALUE: u32 = 0x0501;
const INVALID_OPERATION: u32 = 0x0502;
const OUT_OF_MEMORY: u32 = 0x0505;
const RGBA: u32 = 0x1908;
const UNSIGNED_BYTE: u32 = 0x1401;

#[derive(Clone, Debug)]
pub(super) struct Context {
    node: NodeId,
    webgl2: bool,
    pub(super) targets: attachments::State,
    clear_color: [f64; 4],
    color_mask: [bool; 4],
    scissor: [i32; 4],
    viewport: [i32; 4],
    pack_alignment: usize,
    scissor_enabled: bool,
    error: u32,
    #[cfg(any(target_os = "linux", windows))]
    gpu: gpu::State,
}

impl Context {
    fn clear_bounds(&self, width: usize, height: usize) -> (usize, usize, usize, usize) {
        if !self.scissor_enabled {
            return (0, 0, width, height);
        }
        let [x, y, w, h] = self.scissor;
        let clip = |value: i64, limit: usize| value.clamp(0, limit as i64) as usize;
        (
            clip(i64::from(x), width),
            clip(i64::from(y), height),
            clip(i64::from(x) + i64::from(w), width),
            clip(i64::from(y) + i64::from(h), height),
        )
    }
}

const VENDOR: u32 = 0x1f00;
const RENDERER: u32 = 0x1f01;
const VERSION: u32 = 0x1f02;
const SHADING_LANGUAGE_VERSION: u32 = 0x8b8c;
const UNMASKED_VENDOR: u32 = 0x9245;
const UNMASKED_RENDERER: u32 = 0x9246;
const MAX_TEXTURE_SIZE: u32 = 0x0d33;
const MAX_VIEWPORT_DIMS: u32 = 0x0d3a;
const MAX_RENDERBUFFER_SIZE: u32 = 0x84e8;
const ALIASED_LINE_WIDTH_RANGE: u32 = 0x846e;
const ALIASED_POINT_SIZE_RANGE: u32 = 0x846d;
const VIEWPORT: u32 = 0x0ba2;
const SCISSOR_BOX: u32 = 0x0c10;
const COLOR_CLEAR_VALUE: u32 = 0x0c22;
const COMPRESSED_TEXTURE_FORMATS: u32 = 0x86a3;
const RED_BITS: u32 = 0x0d52;
const GREEN_BITS: u32 = 0x0d53;
const BLUE_BITS: u32 = 0x0d54;
const ALPHA_BITS: u32 = 0x0d55;
const DEPTH_BITS: u32 = 0x0d56;
const STENCIL_BITS: u32 = 0x0d57;
const SUBPIXEL_BITS: u32 = 0x0d50;
const SAMPLES: u32 = 0x80a9;
const MAX_TEXTURE_IMAGE_UNITS: u32 = 0x8872;
const MAX_VERTEX_TEXTURE_IMAGE_UNITS: u32 = 0x8b4c;
const MAX_COMBINED_TEXTURE_IMAGE_UNITS: u32 = 0x8b4d;
const MAX_VERTEX_ATTRIBS: u32 = 0x8869;
const MAX_VERTEX_UNIFORM_VECTORS: u32 = 0x8dfb;
const MAX_VARYING_VECTORS: u32 = 0x8dfc;
const MAX_FRAGMENT_UNIFORM_VECTORS: u32 = 0x8dfd;
const MAX_CUBE_MAP_TEXTURE_SIZE: u32 = 0x851c;
const MAX_3D_TEXTURE_SIZE: u32 = 0x8073;
const FRAMEBUFFER_COMPLETE: u32 = 0x8cd5;
const COMPILE_STATUS: u32 = 0x8b81;
const LINK_STATUS: u32 = 0x8b82;
const ACTIVE_UNIFORMS: u32 = 0x8b86;
const ACTIVE_ATTRIBUTES: u32 = 0x8b89;

const CONSTANTS: &[(&str, u32)] = &[
    ("DEPTH_BUFFER_BIT", 0x100),
    ("STENCIL_BUFFER_BIT", 0x400),
    ("COLOR_BUFFER_BIT", 0x4000),
    ("POINTS", 0x0),
    ("LINES", 0x1),
    ("LINE_LOOP", 0x2),
    ("LINE_STRIP", 0x3),
    ("TRIANGLES", 0x4),
    ("TRIANGLE_STRIP", 0x5),
    ("TRIANGLE_FAN", 0x6),
    ("ZERO", 0x0),
    ("ONE", 0x1),
    ("SRC_COLOR", 0x300),
    ("ONE_MINUS_SRC_COLOR", 0x301),
    ("SRC_ALPHA", 0x302),
    ("ONE_MINUS_SRC_ALPHA", 0x303),
    ("DST_ALPHA", 0x304),
    ("ONE_MINUS_DST_ALPHA", 0x305),
    ("DST_COLOR", 0x306),
    ("ONE_MINUS_DST_COLOR", 0x307),
    ("SRC_ALPHA_SATURATE", 0x308),
    ("FUNC_ADD", 0x8006),
    ("BLEND_EQUATION", 0x8009),
    ("BLEND_EQUATION_RGB", 0x8009),
    ("BLEND_EQUATION_ALPHA", 0x883d),
    ("FUNC_SUBTRACT", 0x800a),
    ("FUNC_REVERSE_SUBTRACT", 0x800b),
    ("BLEND_DST_RGB", 0x80c8),
    ("BLEND_SRC_RGB", 0x80c9),
    ("BLEND_DST_ALPHA", 0x80ca),
    ("BLEND_SRC_ALPHA", 0x80cb),
    ("CONSTANT_COLOR", 0x8001),
    ("ONE_MINUS_CONSTANT_COLOR", 0x8002),
    ("CONSTANT_ALPHA", 0x8003),
    ("ONE_MINUS_CONSTANT_ALPHA", 0x8004),
    ("BLEND_COLOR", 0x8005),
    ("ARRAY_BUFFER", 0x8892),
    ("ELEMENT_ARRAY_BUFFER", 0x8893),
    ("ARRAY_BUFFER_BINDING", 0x8894),
    ("ELEMENT_ARRAY_BUFFER_BINDING", 0x8895),
    ("STREAM_DRAW", 0x88e0),
    ("STATIC_DRAW", 0x88e4),
    ("DYNAMIC_DRAW", 0x88e8),
    ("BUFFER_SIZE", 0x8764),
    ("BUFFER_USAGE", 0x8765),
    ("CURRENT_VERTEX_ATTRIB", 0x8626),
    ("FRONT", 0x404),
    ("BACK", 0x405),
    ("FRONT_AND_BACK", 0x408),
    ("CULL_FACE", 0x0b44),
    ("BLEND", 0x0be2),
    ("DITHER", 0x0bd0),
    ("STENCIL_TEST", 0x0b90),
    ("DEPTH_TEST", 0x0b71),
    ("SCISSOR_TEST", 0x0c11),
    ("POLYGON_OFFSET_FILL", 0x8037),
    ("SAMPLE_ALPHA_TO_COVERAGE", 0x809e),
    ("SAMPLE_COVERAGE", 0x80a0),
    ("NO_ERROR", 0x0),
    ("INVALID_ENUM", 0x500),
    ("INVALID_VALUE", 0x501),
    ("INVALID_OPERATION", 0x502),
    ("OUT_OF_MEMORY", 0x505),
    ("INVALID_FRAMEBUFFER_OPERATION", 0x506),
    ("CONTEXT_LOST_WEBGL", 0x9242),
    ("CW", 0x900),
    ("CCW", 0x901),
    ("LINE_WIDTH", 0x0b21),
    ("ALIASED_POINT_SIZE_RANGE", 0x846d),
    ("ALIASED_LINE_WIDTH_RANGE", 0x846e),
    ("CULL_FACE_MODE", 0x0b45),
    ("FRONT_FACE", 0x0b46),
    ("DEPTH_RANGE", 0x0b70),
    ("DEPTH_WRITEMASK", 0x0b72),
    ("DEPTH_CLEAR_VALUE", 0x0b73),
    ("DEPTH_FUNC", 0x0b74),
    ("STENCIL_CLEAR_VALUE", 0x0b91),
    ("STENCIL_FUNC", 0x0b92),
    ("STENCIL_FAIL", 0x0b94),
    ("STENCIL_PASS_DEPTH_FAIL", 0x0b95),
    ("STENCIL_PASS_DEPTH_PASS", 0x0b96),
    ("STENCIL_REF", 0x0b97),
    ("STENCIL_VALUE_MASK", 0x0b93),
    ("STENCIL_WRITEMASK", 0x0b98),
    ("STENCIL_BACK_FUNC", 0x8800),
    ("STENCIL_BACK_FAIL", 0x8801),
    ("STENCIL_BACK_PASS_DEPTH_FAIL", 0x8802),
    ("STENCIL_BACK_PASS_DEPTH_PASS", 0x8803),
    ("STENCIL_BACK_REF", 0x8ca3),
    ("STENCIL_BACK_VALUE_MASK", 0x8ca4),
    ("STENCIL_BACK_WRITEMASK", 0x8ca5),
    ("VIEWPORT", 0x0ba2),
    ("SCISSOR_BOX", 0x0c10),
    ("COLOR_CLEAR_VALUE", 0x0c22),
    ("COLOR_WRITEMASK", 0x0c23),
    ("UNPACK_ALIGNMENT", 0x0cf5),
    ("PACK_ALIGNMENT", 0x0d05),
    ("MAX_TEXTURE_SIZE", 0x0d33),
    ("MAX_VIEWPORT_DIMS", 0x0d3a),
    ("SUBPIXEL_BITS", 0x0d50),
    ("RED_BITS", 0x0d52),
    ("GREEN_BITS", 0x0d53),
    ("BLUE_BITS", 0x0d54),
    ("ALPHA_BITS", 0x0d55),
    ("DEPTH_BITS", 0x0d56),
    ("STENCIL_BITS", 0x0d57),
    ("POLYGON_OFFSET_UNITS", 0x2a00),
    ("POLYGON_OFFSET_FACTOR", 0x8038),
    ("TEXTURE_BINDING_2D", 0x8069),
    ("SAMPLE_BUFFERS", 0x80a8),
    ("SAMPLES", 0x80a9),
    ("SAMPLE_COVERAGE_VALUE", 0x80aa),
    ("SAMPLE_COVERAGE_INVERT", 0x80ab),
    ("COMPRESSED_TEXTURE_FORMATS", 0x86a3),
    ("DONT_CARE", 0x1100),
    ("FASTEST", 0x1101),
    ("NICEST", 0x1102),
    ("GENERATE_MIPMAP_HINT", 0x8192),
    ("BYTE", 0x1400),
    ("UNSIGNED_BYTE", 0x1401),
    ("SHORT", 0x1402),
    ("UNSIGNED_SHORT", 0x1403),
    ("INT", 0x1404),
    ("UNSIGNED_INT", 0x1405),
    ("FLOAT", 0x1406),
    ("DEPTH_COMPONENT", 0x1902),
    ("ALPHA", 0x1906),
    ("RGB", 0x1907),
    ("RGBA", 0x1908),
    ("LUMINANCE", 0x1909),
    ("LUMINANCE_ALPHA", 0x190a),
    ("UNSIGNED_SHORT_4_4_4_4", 0x8033),
    ("UNSIGNED_SHORT_5_5_5_1", 0x8034),
    ("UNSIGNED_SHORT_5_6_5", 0x8363),
    ("FRAGMENT_SHADER", 0x8b30),
    ("VERTEX_SHADER", 0x8b31),
    ("MAX_VERTEX_ATTRIBS", 0x8869),
    ("MAX_VERTEX_UNIFORM_VECTORS", 0x8dfb),
    ("MAX_VARYING_VECTORS", 0x8dfc),
    ("MAX_COMBINED_TEXTURE_IMAGE_UNITS", 0x8b4d),
    ("MAX_VERTEX_TEXTURE_IMAGE_UNITS", 0x8b4c),
    ("MAX_TEXTURE_IMAGE_UNITS", 0x8872),
    ("MAX_FRAGMENT_UNIFORM_VECTORS", 0x8dfd),
    ("SHADER_TYPE", 0x8b4f),
    ("DELETE_STATUS", 0x8b80),
    ("LINK_STATUS", 0x8b82),
    ("VALIDATE_STATUS", 0x8b83),
    ("ATTACHED_SHADERS", 0x8b85),
    ("ACTIVE_UNIFORMS", 0x8b86),
    ("ACTIVE_ATTRIBUTES", 0x8b89),
    ("SHADING_LANGUAGE_VERSION", 0x8b8c),
    ("CURRENT_PROGRAM", 0x8b8d),
    ("COMPILE_STATUS", 0x8b81),
    ("NEVER", 0x200),
    ("LESS", 0x201),
    ("EQUAL", 0x202),
    ("LEQUAL", 0x203),
    ("GREATER", 0x204),
    ("NOTEQUAL", 0x205),
    ("GEQUAL", 0x206),
    ("ALWAYS", 0x207),
    ("KEEP", 0x1e00),
    ("REPLACE", 0x1e01),
    ("INCR", 0x1e02),
    ("DECR", 0x1e03),
    ("INVERT", 0x150a),
    ("INCR_WRAP", 0x8507),
    ("DECR_WRAP", 0x8508),
    ("VENDOR", 0x1f00),
    ("RENDERER", 0x1f01),
    ("VERSION", 0x1f02),
    ("NEAREST", 0x2600),
    ("LINEAR", 0x2601),
    ("NEAREST_MIPMAP_NEAREST", 0x2700),
    ("LINEAR_MIPMAP_NEAREST", 0x2701),
    ("NEAREST_MIPMAP_LINEAR", 0x2702),
    ("LINEAR_MIPMAP_LINEAR", 0x2703),
    ("TEXTURE_MAG_FILTER", 0x2800),
    ("TEXTURE_MIN_FILTER", 0x2801),
    ("TEXTURE_WRAP_S", 0x2802),
    ("TEXTURE_WRAP_T", 0x2803),
    ("TEXTURE_2D", 0x0de1),
    ("TEXTURE", 0x1702),
    ("TEXTURE_CUBE_MAP", 0x8513),
    ("TEXTURE_BINDING_CUBE_MAP", 0x8514),
    ("TEXTURE_CUBE_MAP_POSITIVE_X", 0x8515),
    ("TEXTURE_CUBE_MAP_NEGATIVE_X", 0x8516),
    ("TEXTURE_CUBE_MAP_POSITIVE_Y", 0x8517),
    ("TEXTURE_CUBE_MAP_NEGATIVE_Y", 0x8518),
    ("TEXTURE_CUBE_MAP_POSITIVE_Z", 0x8519),
    ("TEXTURE_CUBE_MAP_NEGATIVE_Z", 0x851a),
    ("MAX_CUBE_MAP_TEXTURE_SIZE", 0x851c),
    ("TEXTURE0", 0x84c0),
    ("ACTIVE_TEXTURE", 0x84e0),
    ("REPEAT", 0x2901),
    ("CLAMP_TO_EDGE", 0x812f),
    ("MIRRORED_REPEAT", 0x8370),
    ("FLOAT_VEC2", 0x8b50),
    ("FLOAT_VEC3", 0x8b51),
    ("FLOAT_VEC4", 0x8b52),
    ("INT_VEC2", 0x8b53),
    ("INT_VEC3", 0x8b54),
    ("INT_VEC4", 0x8b55),
    ("BOOL", 0x8b56),
    ("BOOL_VEC2", 0x8b57),
    ("BOOL_VEC3", 0x8b58),
    ("BOOL_VEC4", 0x8b59),
    ("FLOAT_MAT2", 0x8b5a),
    ("FLOAT_MAT3", 0x8b5b),
    ("FLOAT_MAT4", 0x8b5c),
    ("SAMPLER_2D", 0x8b5e),
    ("SAMPLER_CUBE", 0x8b60),
    ("VERTEX_ATTRIB_ARRAY_ENABLED", 0x8622),
    ("VERTEX_ATTRIB_ARRAY_SIZE", 0x8623),
    ("VERTEX_ATTRIB_ARRAY_STRIDE", 0x8624),
    ("VERTEX_ATTRIB_ARRAY_TYPE", 0x8625),
    ("VERTEX_ATTRIB_ARRAY_NORMALIZED", 0x886a),
    ("VERTEX_ATTRIB_ARRAY_POINTER", 0x8645),
    ("VERTEX_ATTRIB_ARRAY_BUFFER_BINDING", 0x889f),
    ("IMPLEMENTATION_COLOR_READ_TYPE", 0x8b9a),
    ("IMPLEMENTATION_COLOR_READ_FORMAT", 0x8b9b),
    ("LOW_FLOAT", 0x8df0),
    ("MEDIUM_FLOAT", 0x8df1),
    ("HIGH_FLOAT", 0x8df2),
    ("LOW_INT", 0x8df3),
    ("MEDIUM_INT", 0x8df4),
    ("HIGH_INT", 0x8df5),
    ("FRAMEBUFFER", 0x8d40),
    ("RENDERBUFFER", 0x8d41),
    ("RGBA4", 0x8056),
    ("RGB5_A1", 0x8057),
    ("RGB565", 0x8d62),
    ("DEPTH_COMPONENT16", 0x81a5),
    ("STENCIL_INDEX8", 0x8d48),
    ("DEPTH_STENCIL", 0x84f9),
    ("RENDERBUFFER_WIDTH", 0x8d42),
    ("RENDERBUFFER_HEIGHT", 0x8d43),
    ("RENDERBUFFER_INTERNAL_FORMAT", 0x8d44),
    ("RENDERBUFFER_RED_SIZE", 0x8d50),
    ("RENDERBUFFER_GREEN_SIZE", 0x8d51),
    ("RENDERBUFFER_BLUE_SIZE", 0x8d52),
    ("RENDERBUFFER_ALPHA_SIZE", 0x8d53),
    ("RENDERBUFFER_DEPTH_SIZE", 0x8d54),
    ("RENDERBUFFER_STENCIL_SIZE", 0x8d55),
    ("FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE", 0x8cd0),
    ("FRAMEBUFFER_ATTACHMENT_OBJECT_NAME", 0x8cd1),
    ("FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL", 0x8cd2),
    ("FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE", 0x8cd3),
    ("COLOR_ATTACHMENT0", 0x8ce0),
    ("DEPTH_ATTACHMENT", 0x8d00),
    ("STENCIL_ATTACHMENT", 0x8d20),
    ("DEPTH_STENCIL_ATTACHMENT", 0x821a),
    ("NONE", 0x0),
    ("FRAMEBUFFER_COMPLETE", 0x8cd5),
    ("FRAMEBUFFER_INCOMPLETE_ATTACHMENT", 0x8cd6),
    ("FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT", 0x8cd7),
    ("FRAMEBUFFER_INCOMPLETE_DIMENSIONS", 0x8cd9),
    ("FRAMEBUFFER_UNSUPPORTED", 0x8cdd),
    ("FRAMEBUFFER_BINDING", 0x8ca6),
    ("RENDERBUFFER_BINDING", 0x8ca7),
    ("MAX_RENDERBUFFER_SIZE", 0x84e8),
    ("INVALID_FRAMEBUFFER_OPERATION", 0x506),
    ("UNPACK_FLIP_Y_WEBGL", 0x9240),
    ("UNPACK_PREMULTIPLY_ALPHA_WEBGL", 0x9241),
    ("CONTEXT_LOST_WEBGL", 0x9242),
    ("UNPACK_COLORSPACE_CONVERSION_WEBGL", 0x9243),
    ("BROWSER_DEFAULT_WEBGL", 0x9244),
];

impl Realm {
    pub(super) fn install_webgl(&mut self) -> Prototypes {
        let webgl = self.builtin(ObjectKind::Ordinary);
        let webgl2 = self.builtin(ObjectKind::Ordinary);
        self.objects[webgl2.0].prototype = Some(webgl);
        for (name, prototype) in [
            ("WebGLRenderingContext", webgl),
            ("WebGL2RenderingContext", webgl2),
        ] {
            let constructor = self.function_builtin(name, 0, Native::WebGl(Method::Interface));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
            let tag = self.symbol_key(super::symbols::WellKnown::ToStringTag);
            self.objects[prototype.0]
                .properties
                .insert(tag.clone(), Value::String(name.into()));
            self.objects[prototype.0]
                .descriptors
                .insert(tag, Attributes::data(false, false, true));
        }
        for prototype in [webgl, webgl2] {
            for (name, value) in CONSTANTS {
                self.objects[prototype.0]
                    .properties
                    .insert((*name).into(), Value::Number(f64::from(*value)));
                self.objects[prototype.0]
                    .descriptors
                    .insert((*name).into(), Attributes::data(false, false, true));
            }
        }
        for (name, method, length) in [
            ("getParameter", Method::GetParameter, 1),
            ("getExtension", Method::GetExtension, 1),
            ("getSupportedExtensions", Method::GetSupportedExtensions, 0),
            ("getContextAttributes", Method::GetContextAttributes, 0),
            (
                "getShaderPrecisionFormat",
                Method::GetShaderPrecisionFormat,
                2,
            ),
            ("getShaderParameter", Method::GetShaderParameter, 2),
            ("getProgramParameter", Method::GetProgramParameter, 2),
            ("getAttribLocation", Method::GetAttribLocation, 2),
            ("getUniformLocation", Method::GetUniformLocation, 2),
            ("getError", Method::GetError, 0),
            ("isContextLost", Method::IsContextLost, 0),
            ("readPixels", Method::ReadPixels, 7),
            ("clear", Method::Clear, 1),
            ("clearColor", Method::ClearColor, 4),
            ("colorMask", Method::ColorMask, 4),
            ("scissor", Method::Scissor, 4),
            ("viewport", Method::Viewport, 4),
            ("pixelStorei", Method::PixelStore, 2),
            ("enable", Method::Enable, 1),
            ("disable", Method::Disable, 1),
            ("isEnabled", Method::IsEnabled, 1),
        ] {
            let function = self.function_builtin(name, length, Native::WebGl(method));
            self.install_builtin_method(webgl, name, function);
            self.objects[webgl2.0]
                .properties
                .insert(name.into(), Value::Object(function));
        }
        for (name, length, native) in [
            ("createBuffer", 0u8, Method::Create),
            ("createVertexArray", 0u8, Method::Create),
            ("createTransformFeedback", 0u8, Method::Create),
            ("createQuery", 0u8, Method::Create),
            ("createSampler", 0u8, Method::Create),
            ("createShader", 1u8, Method::Create),
            ("createProgram", 0u8, Method::Create),
            ("getProgramInfoLog", 1u8, Method::GetInfoLog),
            ("getShaderInfoLog", 1u8, Method::GetInfoLog),
            ("getShaderSource", 1u8, Method::GetInfoLog),
            ("getActiveUniform", 2u8, Method::GetActiveInfo),
            ("getActiveAttrib", 2u8, Method::GetActiveInfo),
        ] {
            let function = self.function_builtin(name, length, Native::WebGl(native));
            self.install_builtin_method(webgl, name, function);
            self.objects[webgl2.0]
                .properties
                .insert(name.into(), Value::Object(function));
        }
        for (name, length) in [
            ("clearDepth", 1),
            ("clearStencil", 1),
            ("depthMask", 1),
            ("depthFunc", 1),
            ("depthRange", 2),
            ("stencilMask", 1),
            ("stencilFunc", 3),
            ("stencilOp", 3),
            ("stencilOpSeparate", 4),
            ("stencilFuncSeparate", 4),
            ("stencilMaskSeparate", 2),
            ("blendFunc", 2),
            ("blendFuncSeparate", 4),
            ("blendEquation", 1),
            ("blendEquationSeparate", 2),
            ("blendColor", 4),
            ("cullFace", 1),
            ("frontFace", 1),
            ("lineWidth", 1),
            ("polygonOffset", 2),
            ("hint", 2),
            ("texParameteri", 3),
            ("texParameterf", 3),
            ("generateMipmap", 1),
            ("bindBuffer", 2),
            ("bufferData", 3),
            ("bufferSubData", 3),
            ("deleteBuffer", 1),
            ("shaderSource", 2),
            ("compileShader", 1),
            ("deleteShader", 1),
            ("attachShader", 2),
            ("detachShader", 2),
            ("linkProgram", 1),
            ("useProgram", 1),
            ("deleteProgram", 1),
            ("validateProgram", 1),
            ("uniform1f", 2),
            ("uniform1fv", 2),
            ("uniform1i", 2),
            ("uniform1iv", 2),
            ("uniform2f", 3),
            ("uniform2fv", 2),
            ("uniform2i", 3),
            ("uniform2iv", 2),
            ("uniform3f", 4),
            ("uniform3fv", 2),
            ("uniform3i", 4),
            ("uniform3iv", 2),
            ("uniform4f", 5),
            ("uniform4fv", 2),
            ("uniform4i", 5),
            ("uniform4iv", 2),
            ("uniformMatrix2fv", 3),
            ("uniformMatrix3fv", 3),
            ("uniformMatrix4fv", 3),
            ("vertexAttrib1f", 2),
            ("vertexAttrib1fv", 2),
            ("vertexAttrib2f", 3),
            ("vertexAttrib2fv", 2),
            ("vertexAttrib3f", 4),
            ("vertexAttrib3fv", 2),
            ("vertexAttrib4f", 5),
            ("vertexAttrib4fv", 2),
            ("vertexAttribPointer", 6),
            ("enableVertexAttribArray", 1),
            ("disableVertexAttribArray", 1),
            ("getVertexAttrib", 2),
            ("drawArrays", 3),
            ("drawElements", 4),
            ("finish", 0),
            ("flush", 0),
            ("isBuffer", 1),
            ("isProgram", 1),
            ("isShader", 1),
            ("bindAttribLocation", 3),
            ("getUniform", 2),
            ("getVertexAttribOffset", 2),
            ("vertexAttribDivisor", 2),
            ("drawArraysInstanced", 4),
            ("drawElementsInstanced", 5),
            ("getInternalformatParameter", 3),
        ] {
            let function = self.function_builtin(name, length, Native::WebGl(Method::Noop));
            self.install_builtin_method(webgl, name, function);
            self.objects[webgl2.0]
                .properties
                .insert(name.into(), Value::Object(function));
        }
        #[cfg(any(target_os = "linux", windows))]
        self.install_webgl_gpu_methods(webgl, webgl2);
        let width = self.function_builtin(
            "drawingBufferWidth",
            0,
            Native::WebGl(Method::DrawingBufferWidth),
        );
        let height = self.function_builtin(
            "drawingBufferHeight",
            0,
            Native::WebGl(Method::DrawingBufferHeight),
        );
        let canvas = self.function_builtin("canvas", 0, Native::WebGl(Method::Canvas));
        for prototype in [webgl, webgl2] {
            self.objects[prototype.0].descriptors.insert(
                "drawingBufferWidth".into(),
                Attributes::getter(Value::Object(width)),
            );
            self.objects[prototype.0].descriptors.insert(
                "drawingBufferHeight".into(),
                Attributes::getter(Value::Object(height)),
            );
            self.objects[prototype.0]
                .descriptors
                .insert("canvas".into(), Attributes::getter(Value::Object(canvas)));
        }
        let targets = self.install_gl_targets(webgl, webgl2);
        Prototypes {
            webgl,
            webgl2,
            targets,
        }
    }

    pub(super) fn new_webgl_context(&mut self, node: NodeId, webgl2: bool) -> RuntimeResult<Value> {
        let prototype = self.webgl.as_ref().map(|prototypes| {
            if webgl2 {
                prototypes.webgl2
            } else {
                prototypes.webgl
            }
        });
        let (width, height) = self.webgl_dimensions(node);
        let object = self.object(ObjectKind::WebGl(Box::new(Context {
            node,
            webgl2,
            clear_color: [0.0; 4],
            targets: Default::default(),
            color_mask: [true; 4],
            scissor: [0, 0, width as i32, height as i32],
            viewport: [0, 0, width as i32, height as i32],
            pack_alignment: 4,
            scissor_enabled: false,
            error: 0,
            #[cfg(any(target_os = "linux", windows))]
            gpu: gpu::State::default(),
        })))?;
        if let Some(prototype) = prototype {
            self.objects[object.0].prototype = Some(prototype);
        }
        Ok(Value::Object(object))
    }

    pub(super) fn webgl_context_matches(&self, id: ObjectId, webgl2: bool) -> bool {
        matches!(&self.objects[id.0].kind, ObjectKind::WebGl(context) if context.webgl2 == webgl2)
    }

    fn webgl_dimensions(&self, node: NodeId) -> (u32, u32) {
        let element = self.dom.as_ref().unwrap().document.node(node);
        let width = dimension(element, true).clamp(1, 8192);
        let height = dimension(element, false).clamp(1, 8_000_000 / width);
        (width, height.min(8192))
    }

    fn webgl_state_mut(&mut self, id: ObjectId) -> &mut Context {
        let ObjectKind::WebGl(context) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        context
    }

    fn webgl_error(&mut self, id: ObjectId, error: u32) -> RuntimeResult<Value> {
        let state = self.webgl_state_mut(id);
        if state.error == 0 {
            state.error = error;
        }
        Ok(Value::Undefined)
    }

    fn webgl_clear(
        &mut self,
        context: &Context,
        target: crate::js::runtime::webgl::attachments::Surface,
    ) -> bool {
        let (width, height) = self.gl_dimensions_for(context, target);
        let (x0, y0, x1, y1) = context.clear_bounds(width as usize, height as usize);
        if x0 == x1 || y0 == y1 || !context.color_mask.contains(&true) {
            return true;
        }
        let Some(image) = self.gl_surface_mut(context, target) else {
            return false;
        };
        let rgba = image
            .webgl_rgba
            .get_or_insert_with(|| vec![0; image.pixels.len()].into());
        let color = context
            .clear_color
            .map(|channel| (channel * 255.0).round() as u8);
        let width = width as usize;
        let height = height as usize;
        for y in y0..y1 {
            let start = ((height - 1 - y) * width + x0) * 4;
            let end = start + (x1 - x0) * 4;
            for (pixel, cairo) in rgba[start..end]
                .chunks_exact_mut(4)
                .zip(image.pixels[start..end].chunks_exact_mut(4))
            {
                for (channel, enabled) in context.color_mask.into_iter().enumerate() {
                    if enabled {
                        pixel[channel] = color[channel];
                    }
                }
                cairo.copy_from_slice(&argb(pixel[0], pixel[1], pixel[2], pixel[3]));
            }
        }
        true
    }

    pub(super) fn webgl_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Interface) {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        if let Method::Target(attachments::Method::DrawExtension(owner)) = method {
            return self.gl_draw_buffers(
                owner,
                arguments.first().cloned().unwrap_or(Value::Undefined),
            );
        }
        if matches!(method, Method::Noop) {
            return Ok(Value::Undefined);
        }
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "WebGL context receiver required").into());
        };
        let ObjectKind::WebGl(context) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "WebGL context receiver required").into());
        };
        #[cfg(any(target_os = "linux", windows))]
        if let Method::Gpu(method) = method {
            return self.webgl_gpu_native(method, id, arguments);
        }
        if let Method::Target(method) = method {
            return self.gl_target_native(method, id, &arguments);
        }
        let context = context.as_ref().clone();
        let (width, height) = self.webgl_dimensions(context.node);
        match method {
            Method::Canvas => return self.dom_wrapper(context.node).map(Value::Object),
            Method::DrawingBufferWidth => return Ok(Value::Number(f64::from(width))),
            Method::DrawingBufferHeight => return Ok(Value::Number(f64::from(height))),
            _ => {}
        }
        let argument = arguments.first().cloned().unwrap_or(Value::Undefined);
        match method {
            Method::GetParameter => {
                let pname = super::to_u32(self.as_number(argument)?);
                if let Some(value) = self.gl_parameter(id, pname) {
                    return Ok(value);
                }
                let mut numbers =
                    |values: &[f64]| self.array_values(values.iter().copied().map(Value::Number));
                Ok(match pname {
                    VENDOR | UNMASKED_VENDOR => Value::String("Hayate".into()),
                    RENDERER | UNMASKED_RENDERER => {
                        #[cfg(any(target_os = "linux", windows))]
                        let name = context.gpu.renderer();
                        #[cfg(not(any(target_os = "linux", windows)))]
                        let name = "Hayate software color buffer";
                        Value::String(name.into())
                    }
                    VERSION => Value::String(
                        if context.webgl2 {
                            "WebGL 2.0 (Hayate compatibility)"
                        } else {
                            "WebGL 1.0 (Hayate compatibility)"
                        }
                        .into(),
                    ),
                    SHADING_LANGUAGE_VERSION => Value::String(
                        if context.webgl2 {
                            "WebGL GLSL ES 3.00"
                        } else {
                            "WebGL GLSL ES 1.00"
                        }
                        .into(),
                    ),
                    MAX_TEXTURE_SIZE
                    | MAX_CUBE_MAP_TEXTURE_SIZE
                    | MAX_RENDERBUFFER_SIZE
                    | MAX_3D_TEXTURE_SIZE => Value::Number(16384.0),
                    MAX_VIEWPORT_DIMS => numbers(&[16384.0, 16384.0])?,
                    ALIASED_LINE_WIDTH_RANGE => numbers(&[1.0, 1.0])?,
                    ALIASED_POINT_SIZE_RANGE => numbers(&[1.0, 1024.0])?,
                    VIEWPORT => numbers(&context.viewport.map(f64::from))?,
                    SCISSOR_BOX => numbers(&context.scissor.map(f64::from))?,
                    PACK_ALIGNMENT => Value::Number(context.pack_alignment as f64),
                    SCISSOR_TEST => Value::Boolean(context.scissor_enabled),
                    COLOR_WRITEMASK => {
                        self.array_values(context.color_mask.into_iter().map(Value::Boolean))?
                    }
                    COLOR_CLEAR_VALUE => numbers(&context.clear_color)?,
                    COMPRESSED_TEXTURE_FORMATS => self.array_values(std::iter::empty())?,
                    RED_BITS | GREEN_BITS | BLUE_BITS | ALPHA_BITS => Value::Number(8.0),
                    DEPTH_BITS | STENCIL_BITS | SAMPLES => Value::Number(0.0),
                    SUBPIXEL_BITS => Value::Number(4.0),
                    MAX_TEXTURE_IMAGE_UNITS | MAX_VERTEX_TEXTURE_IMAGE_UNITS => Value::Number(16.0),
                    MAX_COMBINED_TEXTURE_IMAGE_UNITS => Value::Number(32.0),
                    MAX_VERTEX_ATTRIBS => Value::Number(16.0),
                    MAX_VERTEX_UNIFORM_VECTORS | MAX_FRAGMENT_UNIFORM_VECTORS => {
                        Value::Number(1024.0)
                    }
                    MAX_VARYING_VECTORS => Value::Number(30.0),
                    _ => Value::Number(0.0),
                })
            }
            Method::GetExtension => {
                let name = self.as_string(argument)?.to_string_lossy();
                match name.to_ascii_lowercase().as_str() {
                    "webgl_draw_buffers" => self.gl_draw_extension(id),
                    "webgl_debug_renderer_info" => {
                        let extension = self.object(ObjectKind::Ordinary)?;
                        self.set_property(
                            extension,
                            "UNMASKED_VENDOR_WEBGL".into(),
                            Value::Number(f64::from(UNMASKED_VENDOR)),
                        )?;
                        self.set_property(
                            extension,
                            "UNMASKED_RENDERER_WEBGL".into(),
                            Value::Number(f64::from(UNMASKED_RENDERER)),
                        )?;
                        Ok(Value::Object(extension))
                    }
                    "webgl_lose_context" => {
                        let extension = self.object(ObjectKind::Ordinary)?;
                        for name in ["loseContext", "restoreContext"] {
                            let function =
                                self.function_builtin(name, 0, Native::WebGl(Method::Noop));
                            self.set_property(extension, name.into(), Value::Object(function))?;
                        }
                        Ok(Value::Object(extension))
                    }
                    "oes_texture_float"
                    | "oes_texture_half_float"
                    | "oes_element_index_uint"
                    | "oes_standard_derivatives"
                    | "oes_vertex_array_object"
                    | "webgl_depth_texture"
                    | "angle_instanced_arrays"
                    | "ext_texture_filter_anisotropic"
                    | "oes_texture_float_linear"
                    | "oes_texture_half_float_linear"
                    | "ext_blend_minmax"
                    | "ext_disjoint_timer_query"
                    | "webgl_compressed_texture_s3tc"
                    | "webgl_compressed_texture_etc"
                    | "khr_parallel_shader_compile" => {
                        self.object(ObjectKind::Ordinary).map(Value::Object)
                    }
                    _ => Ok(Value::Null),
                }
            }
            Method::GetSupportedExtensions => {
                let mut extensions = vec!["WEBGL_debug_renderer_info", "WEBGL_lose_context"];
                if !context.webgl2 {
                    extensions.push("WEBGL_draw_buffers");
                }
                self.array_values(extensions.iter().map(|name| Value::String((*name).into())))
            }
            Method::GetContextAttributes => {
                let attributes = self.object(ObjectKind::Ordinary)?;
                for (name, value) in [
                    ("alpha", Value::Boolean(true)),
                    ("depth", Value::Boolean(false)),
                    ("stencil", Value::Boolean(false)),
                    ("antialias", Value::Boolean(false)),
                    ("premultipliedAlpha", Value::Boolean(true)),
                    ("preserveDrawingBuffer", Value::Boolean(true)),
                    ("desynchronized", Value::Boolean(false)),
                    ("failIfMajorPerformanceCaveat", Value::Boolean(false)),
                    ("powerPreference", Value::String("default".into())),
                ] {
                    self.set_property(attributes, name.into(), value)?;
                }
                Ok(Value::Object(attributes))
            }
            Method::GetShaderPrecisionFormat => {
                let format = self.object(ObjectKind::Ordinary)?;
                self.set_property(format, "rangeMin".into(), Value::Number(127.0))?;
                self.set_property(format, "rangeMax".into(), Value::Number(127.0))?;
                self.set_property(format, "precision".into(), Value::Number(23.0))?;
                Ok(Value::Object(format))
            }
            Method::GetShaderParameter => {
                let pname = if let Some(value) = arguments.get(1) {
                    super::to_u32(self.as_number(value.clone())?)
                } else {
                    0
                };
                Ok(Value::Boolean(pname == COMPILE_STATUS))
            }
            Method::GetProgramParameter => {
                let pname = if let Some(value) = arguments.get(1) {
                    super::to_u32(self.as_number(value.clone())?)
                } else {
                    0
                };
                Ok(match pname {
                    LINK_STATUS => Value::Boolean(true),
                    ACTIVE_UNIFORMS | ACTIVE_ATTRIBUTES => Value::Number(0.0),
                    _ => Value::Number(0.0),
                })
            }
            Method::GetAttribLocation => Ok(Value::Number(0.0)),
            Method::GetUniformLocation => self.object(ObjectKind::Ordinary).map(Value::Object),
            Method::GetError => Ok(Value::Number(f64::from(std::mem::take(
                &mut self.webgl_state_mut(id).error,
            )))),
            Method::GetInfoLog => Ok(Value::String("".into())),
            Method::GetActiveInfo => {
                let info = self.object(ObjectKind::Ordinary)?;
                self.set_property(info, "name".into(), Value::String("".into()))?;
                self.set_property(info, "size".into(), Value::Number(0.0))?;
                self.set_property(info, "type".into(), Value::Number(0.0))?;
                Ok(Value::Object(info))
            }
            Method::IsContextLost => Ok(Value::Boolean(false)),
            Method::ClearColor => {
                let mut color = [0.0; 4];
                for (channel, slot) in color.iter_mut().enumerate() {
                    let value = self
                        .as_number(arguments.get(channel).cloned().unwrap_or(Value::Undefined))?;
                    *slot = if value.is_nan() {
                        0.0
                    } else {
                        value.clamp(0.0, 1.0)
                    };
                }
                self.webgl_state_mut(id).clear_color = color;
                Ok(Value::Undefined)
            }
            Method::ColorMask => {
                self.webgl_state_mut(id).color_mask = std::array::from_fn(|channel| {
                    arguments.get(channel).is_some_and(Value::truthy)
                });
                Ok(Value::Undefined)
            }
            Method::Scissor | Method::Viewport => {
                let mut rect = [0; 4];
                for (index, coordinate) in rect.iter_mut().enumerate() {
                    let value = arguments.get(index).cloned().unwrap_or(Value::Undefined);
                    *coordinate = super::to_u32(self.as_number(value)?) as i32;
                }
                if rect[2] < 0 || rect[3] < 0 {
                    return self.webgl_error(id, INVALID_VALUE);
                }
                let state = self.webgl_state_mut(id);
                if matches!(method, Method::Scissor) {
                    state.scissor = rect;
                } else {
                    state.viewport = rect;
                }
                Ok(Value::Undefined)
            }
            Method::PixelStore => {
                let name = super::to_u32(self.as_number(argument)?);
                let param = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let param = super::to_u32(self.as_number(param)?);
                self.gl_pixel_store(id, name, param)
            }
            Method::Enable | Method::Disable | Method::IsEnabled => {
                let capability = super::to_u32(self.as_number(argument)?);
                if matches!(method, Method::IsEnabled) {
                    return Ok(Value::Boolean(
                        capability == SCISSOR_TEST && self.webgl_state_mut(id).scissor_enabled,
                    ));
                }
                if capability == SCISSOR_TEST {
                    self.webgl_state_mut(id).scissor_enabled = matches!(method, Method::Enable);
                }
                Ok(Value::Undefined)
            }
            Method::Clear => {
                let mask = super::to_u32(self.as_number(argument)?);
                if mask & !(COLOR_BUFFER_BIT | DEPTH_BUFFER_BIT | STENCIL_BUFFER_BIT) != 0 {
                    return self.webgl_error(id, INVALID_VALUE);
                }
                let context = self.webgl_state_mut(id).clone();
                let targets = match self.gl_draw_targets(&context) {
                    Ok(targets) => targets,
                    Err(error) => return self.webgl_error(id, error),
                };
                if mask & COLOR_BUFFER_BIT != 0 {
                    for target in targets.into_iter().flatten() {
                        if !self.webgl_clear(&context, target) {
                            return self.webgl_error(id, OUT_OF_MEMORY);
                        }
                    }
                }
                Ok(Value::Undefined)
            }
            Method::ReadPixels => self.webgl_read_pixels(id, &arguments),
            Method::Create => self.object(ObjectKind::Ordinary).map(Value::Object),
            _ => Ok(Value::Undefined),
        }
    }

    fn webgl_read_pixels(&mut self, id: ObjectId, arguments: &[Value]) -> RuntimeResult<Value> {
        let mut params = [0; 6];
        for (index, param) in params.iter_mut().enumerate() {
            let value = arguments.get(index).cloned().unwrap_or(Value::Undefined);
            *param = super::to_u32(self.as_number(value)?);
        }
        let [x, y, w, h, format, pixel_type] = params;
        if format != RGBA || pixel_type != UNSIGNED_BYTE {
            return self.webgl_error(id, INVALID_ENUM);
        }
        if (w as i32) < 0 || (h as i32) < 0 {
            return self.webgl_error(id, INVALID_VALUE);
        }
        let Some(Value::Object(pixels)) = arguments.get(6) else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        let ObjectKind::TypedArray(view) = self.objects[pixels.0].kind else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        if view.element != super::binary::Element::U8 {
            return self.webgl_error(id, INVALID_OPERATION);
        }
        let offset =
            if let (true, Some(value)) = (self.webgl_state_mut(id).webgl2, arguments.get(7)) {
                super::to_u32(self.as_number(value.clone())?) as usize
            } else {
                0
            };
        let context = self.webgl_state_mut(id).clone();
        let source = match self.gl_read_target(&context) {
            Ok(source) => source,
            Err(error) => return self.webgl_error(id, error),
        };
        let Some(view) = self.current_view(view) else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        let Some(row_bytes) = (w as usize).checked_mul(4) else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        let Some(stride) = row_bytes.checked_next_multiple_of(context.pack_alignment) else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        let length = if w == 0 || h == 0 {
            Some(0)
        } else {
            stride
                .checked_mul(h as usize - 1)
                .and_then(|length| length.checked_add(row_bytes))
        };
        let Some(end) = length
            .and_then(|length| length.checked_add(offset))
            .filter(|end| *end <= self.byte_view_mut(view).len())
        else {
            return self.webgl_error(id, INVALID_OPERATION);
        };
        if w == 0 || h == 0 {
            return Ok(Value::Undefined);
        }
        let (width, height) = self.gl_dimensions_for(&context, source);
        let image = self.gl_image(&context, source).cloned();
        let target = &mut self.byte_view_mut(view)[offset..end];
        for row in target.chunks_mut(stride) {
            row[..row_bytes].fill(0);
        }
        if let Some(source) = image.as_ref().and_then(|image| image.webgl_rgba.as_ref()) {
            let x = i64::from(x as i32);
            let y = i64::from(y as i32);
            let left = x.max(0);
            let right = (x + i64::from(w)).min(i64::from(width));
            if left < right {
                let row_bytes = (right - left) as usize * 4;
                for row in y.max(0)..(y + i64::from(h)).min(i64::from(height)) {
                    let start =
                        ((i64::from(height) - 1 - row) * i64::from(width) + left) as usize * 4;
                    let dest = (row - y) as usize * stride + (left - x) as usize * 4;
                    target[dest..dest + row_bytes]
                        .copy_from_slice(&source[start..start + row_bytes]);
                }
            }
        }
        Ok(Value::Undefined)
    }
}

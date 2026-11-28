//! Title `ID3D12PipelineLibrary` objects (`CreatePipelineLibrary`). Console
//! serialized libraries do not load on the host GPU; [`create`] hands out an
//! empty token library and `Load*` still create guest PSOs like
//! `CreateGraphics*` / `CreatePipelineState`, with host compile promoted via
//! [`super::make::want`].

#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMPUTE_PIPELINE_STATE_DESC, D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    D3D12_PIPELINE_STATE_STREAM_DESC, D3D12_SHADER_BYTECODE,
};
use windows::core::{Interface, PCWSTR};

use crate::object::{self, E_INVALIDARG, E_POINTER, HRESULT, Iid, Object, PIPELINE_LIBRARY, S_OK, Table, This, guid};
use crate::pipeline::{Bytecode, ComputeHead, GraphicsHead, StreamDesc};

pub(crate) const LIBRARY_IIDS: [Iid; 2] = [
    guid(
        0x80aabfc8,
        0x6153,
        0x4d86,
        [0x93, 0x6b, 0xf6, 0x93, 0x09, 0x44, 0x4f, 0xf8],
    ),
    guid(
        0x76cc551f,
        0xc6c8,
        0x47ee,
        [0xa6, 0x40, 0x66, 0x09, 0x6c, 0x4e, 0x35, 0x54],
    ),
];

#[repr(C)]
struct GuestLibrary {
    object: Object,
}

fn bytecode(b: &D3D12_SHADER_BYTECODE) -> Bytecode {
    Bytecode {
        code: b.pShaderBytecode as *const u8,
        size: b.BytecodeLength,
    }
}

fn root_sig(desc: &D3D12_GRAPHICS_PIPELINE_STATE_DESC) -> This {
    desc.pRootSignature
        .as_ref()
        .map(|r| Interface::as_raw(r).cast())
        .unwrap_or(std::ptr::null_mut())
}

/// Device `CreatePipelineLibrary` (vtable 0x290).
pub(crate) extern "system" fn create(
    _: This,
    _blob: *const c_void,
    size: usize,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    static WARNED: AtomicBool = AtomicBool::new(false);
    if size > 0 && !WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            bytes = size,
            "CreatePipelineLibrary: the title's serialized library is not loaded on the host (Xbox blob); Load* still create PSOs and promote host compile"
        );
    }
    let library = Box::new(GuestLibrary {
        object: Object::new(&FUNCTIONS),
    });
    object::hand_out(PIPELINE_LIBRARY, library, iid, &LIBRARY_IIDS, out)
}

extern "system" fn query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    object::answer(
        PIPELINE_LIBRARY,
        iid,
        object::is(iid, &LIBRARY_IIDS).then_some(this),
        out,
    )
}

extern "system" fn release(this: This) -> u32 {
    object::release_boxed::<GuestLibrary>(this)
}

extern "system" fn get_serialized_size(_: This) -> usize {
    0
}

extern "system" fn store_pipeline(_: This, _: PCWSTR, _: This) -> HRESULT {
    object::ignore()
}

extern "system" fn load_graphics(
    _: This,
    _name: PCWSTR,
    desc: *const D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a graphics PSO description.
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let head = GraphicsHead {
        root: root_sig(desc),
        stages: [
            bytecode(&desc.VS),
            bytecode(&desc.PS),
            bytecode(&desc.DS),
            bytecode(&desc.HS),
            bytecode(&desc.GS),
        ],
    };
    let hr = super::create_graphics(std::ptr::null(), &head, iid, out);
    if hr == S_OK {
        super::promote_host_compile(out);
    }
    hr
}

extern "system" fn load_compute(
    _: This,
    _name: PCWSTR,
    desc: *const D3D12_COMPUTE_PIPELINE_STATE_DESC,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let root = desc
        .pRootSignature
        .as_ref()
        .map(|r| Interface::as_raw(r).cast())
        .unwrap_or(std::ptr::null_mut());
    let head = ComputeHead {
        root,
        stage: bytecode(&desc.CS),
    };
    let hr = super::create_compute(std::ptr::null(), &head, iid, out);
    if hr == S_OK {
        super::promote_host_compile(out);
    }
    hr
}

extern "system" fn load_pipeline(
    _: This,
    _name: PCWSTR,
    desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let stream = StreamDesc {
        size: desc.SizeInBytes,
        stream: desc.pPipelineStateSubobjectStream as *const u8,
    };
    let hr = super::create_stream(std::ptr::null(), &stream, iid, out);
    if hr == S_OK {
        super::promote_host_compile(out);
    }
    hr
}

static FUNCTIONS: Table<20> = {
    let mut f = object::d3d12_object(object::missing_table::<PIPELINE_LIBRARY, 20>());
    f[0] = query as *const ();
    f[2] = release as *const ();
    f[7] = object::parent_device as *const (); // 0x38 GetDevice
    f[8] = get_serialized_size as *const (); // 0x40
    f[9] = store_pipeline as *const (); // 0x48
    f[10] = load_graphics as *const (); // 0x50
    f[11] = load_compute as *const (); // 0x48 + ... 0x58
    f[12] = load_pipeline as *const (); // ID3D12PipelineLibrary1::LoadPipeline
    Table(f)
};
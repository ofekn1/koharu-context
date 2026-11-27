pub use crate::{
    atc_cuda_device_count, atc_cuda_is_available, atc_cudnn_is_available, atc_manual_seed,
    atc_manual_seed_all, atc_set_benchmark_cudnn, atc_set_user_enabled_cudnn, atc_synchronize,
    atc_user_enabled_cudnn,
};

// Fork: the shim this fork loads (koharu-rs/torch v2.13.0.7) has no entry point for emptying the
// caching allocator; upstream added `aten_empty_cache` to its libtorch 2.15 shim (koharu-rs/koharu
// c60ea084 and 8e725fbf call it). Libtorch's own `torch_cpu` exports ATen's public
// `at::accelerator::emptyCache()`, which takes and returns nothing, so it's bound by its mangled
// name instead, from the copy already in the process.
#[cfg(target_os = "windows")]
const TORCH_CPU: &str = "torch_cpu.dll";
#[cfg(target_os = "windows")]
const EMPTY_CACHE: &[u8] = b"?emptyCache@accelerator@at@@YAXXZ\0";
#[cfg(target_os = "linux")]
const TORCH_CPU: &str = "libtorch_cpu.so";
#[cfg(target_os = "linux")]
const EMPTY_CACHE: &[u8] = b"_ZN2at11accelerator10emptyCacheEv\0";

#[cfg(target_os = "windows")]
fn torch_cpu() -> Option<libloading::Library> {
    libloading::os::windows::Library::open_already_loaded(TORCH_CPU)
        .ok()
        .map(Into::into)
}

#[cfg(target_os = "linux")]
fn torch_cpu() -> Option<libloading::Library> {
    unsafe {
        libloading::os::unix::Library::open(
            Some(TORCH_CPU),
            libloading::os::unix::RTLD_LAZY | libc::RTLD_NOLOAD,
        )
    }
    .ok()
    .map(Into::into)
}

// CUDA and HIP builds of libtorch exist only for Windows and Linux.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn torch_cpu() -> Option<libloading::Library> {
    None
}

/// Whether libtorch is loaded in this process, so its other functions can be called without
/// loading it.
pub fn at_libtorch_loaded() -> bool {
    torch_cpu().is_some()
}

/// Calls `at::accelerator::emptyCache()`, which gives the device what libtorch's caching
/// allocator keeps of freed tensors. Answers false without calling it when libtorch isn't loaded.
///
/// # Safety
///
/// A CUDA or HIP device must be present: without an accelerator it throws a C++ exception, which
/// nothing catches.
pub unsafe fn at_accelerator_empty_cache() -> bool {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    if let Some(library) = torch_cpu()
        && let Ok(empty_cache) =
            unsafe { library.get::<unsafe extern "C-unwind" fn()>(EMPTY_CACHE) }
    {
        unsafe { empty_cache() };
        return true;
    }
    false
}

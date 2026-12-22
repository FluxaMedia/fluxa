#[cfg(target_os = "linux")]
mod app;
#[cfg(target_os = "linux")]
mod avoc;
#[cfg(target_os = "linux")]
mod cpu;
#[cfg(target_os = "linux")]
mod ffi;
#[cfg(target_os = "linux")]
mod gpu;
#[cfg(target_os = "linux")]
mod ime;
#[cfg(target_os = "linux")]
mod prof;
#[cfg(target_os = "linux")]
mod remote;
#[cfg(target_os = "linux")]
mod vblank;
#[cfg(target_os = "linux")]
mod video_path;

#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

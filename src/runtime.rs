use core::alloc::{GlobalAlloc, Layout};
use core::arch::{asm, global_asm};
use core::ffi::c_void;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;

use windows_sys::Win32::System::Memory::{
    GetProcessHeap, HEAP_ZERO_MEMORY, HeapAlloc, HeapFree, HeapReAlloc,
};
use windows_sys::Win32::System::Threading::ExitProcess;

/// Global allocator backed directly by the native Win32 process heap (zero MSVC CRT).
pub struct WinHeapAllocator;

#[global_allocator]
static ALLOCATOR: WinHeapAllocator = WinHeapAllocator;

unsafe impl GlobalAlloc for WinHeapAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let heap = unsafe { GetProcessHeap() };
        if heap.is_null() {
            return null_mut();
        }
        let size = layout.size().max(1);
        if layout.align() <= 16 {
            unsafe { HeapAlloc(heap, 0, size) as *mut u8 }
        } else {
            unsafe { alloc_aligned(heap, size, layout.align(), 0) }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let heap = unsafe { GetProcessHeap() };
        if heap.is_null() {
            return null_mut();
        }
        let size = layout.size().max(1);
        if layout.align() <= 16 {
            unsafe { HeapAlloc(heap, HEAP_ZERO_MEMORY, size) as *mut u8 }
        } else {
            unsafe { alloc_aligned(heap, size, layout.align(), HEAP_ZERO_MEMORY) }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ptr.is_null() {
            return;
        }
        let heap = unsafe { GetProcessHeap() };
        if heap.is_null() {
            return;
        }
        if layout.align() <= 16 {
            unsafe {
                HeapFree(heap, 0, ptr as *const _);
            }
        } else {
            let raw = unsafe { *(ptr as *const usize).sub(1) } as *const c_void;
            unsafe {
                HeapFree(heap, 0, raw);
            }
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let heap = unsafe { GetProcessHeap() };
        if heap.is_null() {
            return null_mut();
        }
        let new_size = new_size.max(1);
        if layout.align() <= 16 {
            unsafe { HeapReAlloc(heap, 0, ptr as *const _, new_size) as *mut u8 }
        } else {
            let new_ptr = unsafe { alloc_aligned(heap, new_size, layout.align(), 0) };
            if !new_ptr.is_null() {
                let copy_len = layout.size().min(new_size);
                unsafe {
                    core::ptr::copy_nonoverlapping(ptr, new_ptr, copy_len);
                    self.dealloc(ptr, layout);
                }
            }
            new_ptr
        }
    }
}

unsafe fn alloc_aligned(
    heap: windows_sys::Win32::Foundation::HANDLE,
    size: usize,
    align: usize,
    flags: u32,
) -> *mut u8 {
    let Some(extra) = align.checked_add(size_of::<usize>()) else {
        return null_mut();
    };
    let Some(total) = size.checked_add(extra) else {
        return null_mut();
    };
    let raw = unsafe { HeapAlloc(heap, flags, total) as usize };
    if raw == 0 {
        return null_mut();
    }
    let aligned = (raw + size_of::<usize>() + align - 1) & !(align - 1);
    unsafe {
        *(aligned as *mut usize).sub(1) = raw;
    }
    aligned as *mut u8
}

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    unsafe {
        ExitProcess(1);
    }
}

/// Required by MSVC codegen whenever any floating-point symbol is referenced.
#[unsafe(no_mangle)]
pub static _fltused: i32 = 0;

/// Stub for precompiled `core`/`alloc` SEH unwind references (never invoked with `panic = "abort"`).
#[unsafe(no_mangle)]
pub extern "C" fn __CxxFrameHandler3() -> i32 {
    0
}

// Standard x86_64 Windows stack probe emitted by LLVM/MSVC for frames >= 4 KB.
#[cfg(target_arch = "x86_64")]
global_asm!(
    ".global __chkstk",
    "__chkstk:",
    "sub rsp, 16",
    "mov [rsp], r10",
    "mov [rsp + 8], r11",
    "xor r11, r11",
    "lea r10, [rsp + 24]",
    "sub r10, rax",
    "cmovb r10, r11",
    "mov r11, gs:[16]",
    "cmp r10, r11",
    "jae 2f",
    "and r10, -4096",
    "1:",
    "lea r11, [r11 - 4096]",
    "mov byte ptr [r11], 0",
    "cmp r10, r11",
    "jne 1b",
    "2:",
    "mov r10, [rsp]",
    "mov r11, [rsp + 8]",
    "add rsp, 16",
    "ret",
);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcpy(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    if n != 0 {
        unsafe {
            asm!(
                "cld",
                "rep movsb",
                inout("rdi") dst => _,
                inout("rsi") src => _,
                inout("rcx") n => _,
                options(nostack),
            );
        }
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memmove(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    if n == 0 || core::ptr::eq(dst, src) {
        return dst;
    }
    let d_addr = dst as usize;
    let s_addr = src as usize;
    if d_addr < s_addr || d_addr >= s_addr.wrapping_add(n) {
        unsafe { memcpy(dst, src, n) }
    } else {
        let d_end = unsafe { (dst as *mut u8).add(n - 1) };
        let s_end = unsafe { (src as *const u8).add(n - 1) };
        unsafe {
            asm!(
                "std",
                "rep movsb",
                "cld",
                inout("rdi") d_end => _,
                inout("rsi") s_end => _,
                inout("rcx") n => _,
                options(nostack),
            );
        }
        dst
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset(dst: *mut c_void, val: i32, n: usize) -> *mut c_void {
    if n != 0 {
        unsafe {
            asm!(
                "cld",
                "rep stosb",
                inout("rdi") dst => _,
                in("al") val as u8,
                inout("rcx") n => _,
                options(nostack),
            );
        }
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    let pa = a as *const u8;
    let pb = b as *const u8;
    let mut i = 0usize;
    while i < n {
        let va = unsafe { core::ptr::read_volatile(pa.add(i)) };
        let vb = unsafe { core::ptr::read_volatile(pb.add(i)) };
        if va != vb {
            return (va as i32) - (vb as i32);
        }
        i += 1;
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strlen(s: *const i8) -> usize {
    let mut i = 0usize;
    while unsafe { core::ptr::read_volatile(s.add(i)) } != 0 {
        i += 1;
    }
    i
}

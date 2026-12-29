//! Linear framebuffer provided by the boot loader.

use ynot_boot_protocol::{BootInfo, PixelFormat};
use ynot_kernel_core::console::{Color, Surface};

pub struct LinearFramebuffer {
    base: *mut u32,
    width: usize,
    height: usize,
    stride: usize,
    format: PixelFormat,
}

// SAFETY: the pointer refers to device memory that is mapped for the life of
// the kernel and is reachable only through this value.
unsafe impl Send for LinearFramebuffer {}

impl LinearFramebuffer {
    /// # Safety
    /// `info` must come from the loader, and this must be called only once.
    pub unsafe fn from_boot_info(info: &BootInfo) -> Option<Self> {
        let fb = &info.framebuffer;
        fb.is_usable().then(|| Self {
            base: (info.direct_map_base + fb.phys) as *mut u32,
            width: fb.width as usize,
            height: fb.height as usize,
            stride: fb.stride as usize,
            format: fb.format,
        })
    }
}

impl Surface for LinearFramebuffer {
    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        self.height
    }

    fn fill(&mut self, x: usize, y: usize, width: usize, height: usize, color: Color) {
        let bytes = if self.format == PixelFormat::RGBX {
            [color.r, color.g, color.b, 0]
        } else {
            [color.b, color.g, color.r, 0]
        };
        let pixel = u32::from_le_bytes(bytes);
        for row in y..y.saturating_add(height).min(self.height) {
            for column in x..x.saturating_add(width).min(self.width) {
                // SAFETY: `row < height` and `column < width <= stride`, and
                // `is_usable` checked that stride * height pixels fit.
                unsafe {
                    self.base
                        .add(row * self.stride + column)
                        .write_volatile(pixel)
                }
            }
        }
    }
}

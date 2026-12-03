//! Haiku: frames go from the GPU straight into the screen's frame buffer.
//!
//! The window hands the frame buffer out as a `BDirectWindow` does
//! (`src/haiku/direct.cpp`): where the screen's pixels are, where the
//! terminal is on the screen, and which rectangles of it show. A Vulkan
//! driver that can use host memory as a buffer
//! (`VK_EXT_external_memory_host`: Mesa's for a real GPU, not Venus in a VM)
//! takes the frame buffer as one, and a frame is then one GPU copy per
//! visible rectangle. The other way costs a copy into host memory, one into
//! a bitmap and the app_server's copy of that to the screen.

use std::ffi::c_void;

use ash::vk;

use super::{color_layers, Check, Result};

#[repr(C)]
struct RawRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// `TeminoDirect` in `src/haiku/direct.cpp`.
#[repr(C)]
struct RawDirect {
    bits: *mut u8,
    bytes_per_row: i32,
    screen_height: i32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    clip_count: i32,
    clips: *const RawRect,
}

extern "C" {
    fn temino_direct_begin(out: *mut RawDirect) -> bool;
    fn temino_direct_end(drawn: bool);
}

const HOST: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT;

/// The frame buffer as a Vulkan buffer.
struct Screen {
    bits: *mut u8,
    size: u64,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
}

pub struct Direct {
    host: ash::ext::external_memory_host::Device,
    /// Host memory comes in whole multiples of this, starting on one.
    alignment: u64,
    screen: Option<Screen>,
    /// Times in a row the driver would not take the frame buffer.
    refused: u32,
}

/// One frame's way to the screen. While this lives the window's place on
/// the screen can't change (the app_server waits), so it must not outlive
/// the frame's drawing.
pub struct Frame {
    pub buffer: vk::Buffer,
    /// What to copy where: one entry per visible rectangle.
    pub regions: Vec<vk::BufferImageCopy>,
    /// Set once the GPU has written the frame.
    pub drawn: bool,
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: a Frame exists only between a true temino_direct_begin()
        // and this call, on the thread that made it.
        unsafe { temino_direct_end(self.drawn) }
    }
}

impl Direct {
    /// For a device made with `VK_EXT_external_memory_host` on.
    pub fn new(instance: &ash::Instance, physical: vk::PhysicalDevice, device: &ash::Device) -> Direct {
        let mut host = vk::PhysicalDeviceExternalMemoryHostPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut host);
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        Direct {
            alignment: host.min_imported_host_pointer_alignment.max(1),
            host: ash::ext::external_memory_host::Device::new(instance, device),
            screen: None,
            refused: 0,
        }
    }

    /// The way to the screen for a frame of `width` by `height` pixels, or
    /// `None` when there is none now (no direct access, window hidden, or a
    /// driver that won't take the frame buffer).
    pub fn begin(&mut self, device: &ash::Device, width: u32, height: u32) -> Option<Frame> {
        if self.refused >= 3 {
            return None;
        }
        let mut raw = std::mem::MaybeUninit::<RawDirect>::zeroed();
        // SAFETY: the shim fills `raw` when it returns true, and its pointers
        // stay valid until temino_direct_end(), which Frame's drop calls.
        let raw = unsafe {
            if !temino_direct_begin(raw.as_mut_ptr()) {
                return None;
            }
            raw.assume_init()
        };
        let mut frame = Frame { buffer: vk::Buffer::null(), regions: Vec::new(), drawn: false };
        let pitch = raw.bytes_per_row as u64;
        let size = (pitch * raw.screen_height as u64).next_multiple_of(self.alignment);
        if !(raw.bits as u64).is_multiple_of(self.alignment) || !pitch.is_multiple_of(4) || size == 0 {
            return None;
        }
        if self.screen.as_ref().is_some_and(|screen| screen.bits != raw.bits || screen.size != size) {
            self.release(device);
        }
        if self.screen.is_none() {
            match self.import(device, raw.bits, size) {
                Ok(screen) => {
                    crate::trace(&format!("gpu: frames go straight to the screen ({size} bytes of it)"));
                    self.screen = Some(screen);
                    self.refused = 0;
                }
                Err(error) => {
                    crate::trace(&format!("gpu: no direct way to the screen: {error}"));
                    self.refused += 1;
                    return None;
                }
            }
        }
        frame.buffer = self.screen.as_ref()?.buffer;
        // The frame may be of another size than the view for a moment,
        // while the window is being resized.
        let right = raw.left + raw.width.min(width as i32);
        let bottom = raw.top + raw.height.min(height as i32);
        // SAFETY: `clips` points at `clip_count` rectangles (see above).
        let clips = unsafe { std::slice::from_raw_parts(raw.clips, raw.clip_count.max(0) as usize) };
        for clip in clips {
            let (x0, y0) = (clip.left.max(raw.left), clip.top.max(raw.top));
            let (x1, y1) = ((clip.right + 1).min(right), (clip.bottom + 1).min(bottom));
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            frame.regions.push(vk::BufferImageCopy {
                buffer_offset: y0 as u64 * pitch + x0 as u64 * 4,
                buffer_row_length: (pitch / 4) as u32,
                buffer_image_height: 0,
                image_subresource: color_layers(),
                image_offset: vk::Offset3D { x: x0 - raw.left, y: y0 - raw.top, z: 0 },
                image_extent: vk::Extent3D { width: (x1 - x0) as u32, height: (y1 - y0) as u32, depth: 1 },
            });
        }
        Some(frame)
    }

    fn import(&self, device: &ash::Device, bits: *mut u8, size: u64) -> Result<Screen> {
        let mut external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(HOST);
        let info = vk::BufferCreateInfo::default()
            .size(size)
            .usage(vk::BufferUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .push_next(&mut external);
        let buffer = unsafe { device.create_buffer(&info, None) }.check("vkCreateBuffer (screen)")?;
        let memory = self.import_memory(device, buffer, bits, size).inspect_err(|_| unsafe {
            device.destroy_buffer(buffer, None);
        })?;
        Ok(Screen { bits, size, buffer, memory })
    }

    fn import_memory(
        &self,
        device: &ash::Device,
        buffer: vk::Buffer,
        bits: *mut u8,
        size: u64,
    ) -> Result<vk::DeviceMemory> {
        let mut properties = vk::MemoryHostPointerPropertiesEXT::default();
        // ash has no wrapper for this one.
        let query = self.host.fp().get_memory_host_pointer_properties_ext;
        unsafe { query(self.host.device(), HOST, bits as *const c_void, &mut properties) }
            .result()
            .check("vkGetMemoryHostPointerPropertiesEXT")?;
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let types = properties.memory_type_bits & requirements.memory_type_bits;
        if types == 0 || requirements.size > size {
            return Err("the driver has no memory type for the screen".into());
        }
        let mut import =
            vk::ImportMemoryHostPointerInfoEXT::default().handle_type(HOST).host_pointer(bits as *mut c_void);
        let allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(size)
            .memory_type_index(types.trailing_zeros())
            .push_next(&mut import);
        let memory = unsafe { device.allocate_memory(&allocate, None) }.check("vkAllocateMemory (screen)")?;
        unsafe { device.bind_buffer_memory(buffer, memory, 0) }.check("vkBindBufferMemory (screen)").inspect_err(
            |_| unsafe {
                device.free_memory(memory, None);
            },
        )?;
        Ok(memory)
    }

    /// Lets go of the frame buffer. The device must be idle.
    pub fn release(&mut self, device: &ash::Device) {
        if let Some(screen) = self.screen.take() {
            unsafe {
                device.destroy_buffer(screen.buffer, None);
                device.free_memory(screen.memory, None);
            }
        }
    }
}

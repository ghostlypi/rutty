//! Vulkan 1.3 backend: one pipeline, one draw call of three vertices per frame.
use crate::graphics;
use crate::screen::{Atlas, CLEAN, COLOR_SIZE, Cell, MASK_SIZE, Span, widen};
use ash::{Device, Entry, Instance, khr, vk};
use std::collections::HashMap;
use std::ffi::CStr;
use winit::raw_window_handle::{RawDisplayHandle, RawWindowHandle};

type R<T> = Result<T, vk::Result>;
const FRAMES: usize = 2;

/// Must match `Params` in shader.wgsl.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Params {
    pub grid: [i32; 2],
    pub cell: [i32; 2],
    pub pad: [i32; 2],
    pub cursor: [i32; 2],
    pub cursor_shape: u32,
    pub cursor_width: i32,
    pub cursor_color: u32,
    pub background: u32,
    pub line_y: i32,
    pub line_h: i32,
    pub strike_y: i32,
    pub _pad: i32,
    pub inv_cell: [f32; 2],
}

struct Buffer {
    buf: vk::Buffer,
    mem: vk::DeviceMemory,
    ptr: *mut u8,
    size: usize,
}

struct Image {
    img: vk::Image,
    mem: vk::DeviceMemory,
    view: vk::ImageView,
}

/// Must match `Params` in image.wgsl.
#[repr(C)]
struct ImageParams {
    dst: [f32; 4],
    src: [f32; 4],
    screen: [f32; 2],
    _pad: [f32; 2],
}

/// Images to show, and those the GPU has yet to take or let go of.
#[derive(Default)]
pub struct Pictures {
    pub draws: Vec<graphics::Draw>,
    pub uploads: Vec<graphics::Upload>,
    pub freed: Vec<u64>,
}

struct Texture {
    size: (u32, u32),
    image: Image,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
}

/// Pipeline for images, made when the first one arrives.
struct Blit {
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    sets: vk::DescriptorSetLayout,
}

struct Frame {
    /// Released once this frame's fence says nothing older is running.
    trash: (Vec<Buffer>, Vec<Texture>),
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    acquired: vk::Semaphore,
    set: vk::DescriptorSet,
    cells: Buffer,
    staging: Buffer,
    /// Start and end timestamps, when `timed` says they were written.
    query: vk::QueryPool,
    timed: bool,
}

struct Target {
    img: vk::Image,
    view: vk::ImageView,
    rendered: vk::Semaphore,
    /// What changed since this image was last drawn; None means all of it.
    pending: Option<Vec<Span>>,
}

pub struct Gpu {
    _entry: Entry,
    _instance: Instance,
    dev: Device,
    phys: vk::PhysicalDevice,
    mem: vk::PhysicalDeviceMemoryProperties,
    queue: vk::Queue,
    surface_fn: khr::surface::Instance,
    surface: vk::SurfaceKHR,
    swap_fn: khr::swapchain::Device,
    swapchain: vk::SwapchainKHR,
    targets: Vec<Target>,
    format: vk::SurfaceFormatKHR,
    mode: vk::PresentModeKHR,
    pub extent: vk::Extent2D,
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    blit: Option<Blit>,
    textures: HashMap<u64, Texture>,
    frames: Vec<Frame>,
    frame: usize,
    atlas: [Image; 2],
    atlas_ready: bool,
    incremental: bool,
    fresh: bool,
    pub name: String,
    /// GPU milliseconds per frame, collected only when `Some`.
    pub gpu_ms: Option<Vec<f32>>,
    tick_ns: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    /// The GPU that drives the display.
    Auto,
    Integrated,
    Discrete,
}

impl Choice {
    pub fn parse(s: &str) -> Option<Choice> {
        Some(match s {
            "auto" => Choice::Auto,
            "integrated" => Choice::Integrated,
            "discrete" => Choice::Discrete,
            _ => return None,
        })
    }
}

/// Limit the Vulkan loader to the driver of the GPU we want. Loading every driver is slow
/// (llvmpipe pulls in LLVM) and wakes a sleeping discrete GPU.
/// Call before any thread starts; returns whether the variable was set.
pub fn restrict_drivers(_choice: Choice) -> bool {
    #[cfg(target_os = "macos")]
    {
        // Only errors, or MoltenVK prints pages.
        let quiet = std::env::var_os(MOLTENVK_LOG).is_none();
        if quiet {
            // SAFETY: as below.
            unsafe { std::env::set_var(MOLTENVK_LOG, "1") };
        }
        return quiet;
    }
    #[cfg(not(target_os = "macos"))]
    restrict(_choice)
}

#[cfg(target_os = "macos")]
const MOLTENVK_LOG: &str = "MVK_CONFIG_LOG_LEVEL";

#[cfg(not(target_os = "macos"))]
fn restrict(choice: Choice) -> bool {
    const VAR: &str = "VK_LOADER_DRIVERS_SELECT";
    let user_choice = [VAR, "VK_DRIVER_FILES", "VK_ICD_FILENAMES"];
    if user_choice.iter().any(|v| std::env::var_os(v).is_some()) {
        return false;
    }
    // Rank by firmware display, then internal panel, then connected monitors. Integrated GPUs that are not
    // VGA-class have no boot_vga file. These reads are cached and do not wake a GPU.
    let mut cards: Vec<(bool, bool, usize, String)> = vec![];
    for e in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default().trim().to_owned();
        let connected = std::fs::read_dir(e.path()).into_iter().flatten().flatten();
        let connected = connected.filter(|c| read(c.path().join("status")) == "connected");
        let outputs: Vec<_> = connected.map(|c| c.file_name().to_string_lossy().into_owned()).collect();
        let panel = outputs.iter().any(|o| o.contains("-eDP-"));
        let dev = e.path().join("device");
        cards.push((read(dev.join("boot_vga")) == "1", panel, outputs.len(), read(dev.join("vendor"))));
    }
    cards.sort();
    let main = cards.last().filter(|c| c.0 || c.2 > 0 || cards.len() == 1);
    let main = match choice {
        Choice::Auto => main,
        // On a hybrid laptop the display GPU is the integrated one. Otherwise load every
        // driver and let the device type decide.
        Choice::Integrated => main.filter(|c| c.1),
        Choice::Discrete if cards.len() == 2 && main.is_some_and(|c| c.1) => cards.first(),
        Choice::Discrete => None,
    };
    let glob = match main.map(|c| c.3.as_str()) {
        Some("0x1002") => "radeon_icd*",
        Some("0x8086") => "intel_*",
        Some("0x10de") => "nvidia_icd*,nouveau_icd*",
        _ => return false,
    };
    // SAFETY: called first thing in main, while single-threaded.
    unsafe { std::env::set_var(VAR, glob) };
    true
}

pub fn unrestrict_drivers() {
    // SAFETY: only called from the main thread before the shell is spawned.
    unsafe { std::env::remove_var("VK_LOADER_DRIVERS_SELECT") };
    #[cfg(target_os = "macos")]
    unsafe { std::env::remove_var(MOLTENVK_LOG) };
}

/// The driver in the app, without a Vulkan loader in between: there is only one.
#[cfg(target_os = "macos")]
fn load() -> Result<Entry, String> {
    let given = std::env::var_os("RUTTY_VULKAN_DRIVER").map(std::path::PathBuf::from);
    let ours = || {
        let dir = crate::mac::contents()?.join("Frameworks");
        ["libvulkan_kosmickrisp.dylib", "libMoltenVK.dylib"].iter().map(|n| dir.join(n)).find(|p| p.is_file())
    };
    let Some(path) = given.or_else(ours) else {
        // SAFETY: runs the initialisers of the Vulkan loader.
        return unsafe { Entry::load() }.map_err(|e| format!("cannot load libvulkan: {e}"));
    };
    let fail = |e: libloading::Error| format!("cannot load {}: {e}", path.display());
    // SAFETY: a Vulkan driver, whose entry point has this type. It is never unloaded.
    unsafe {
        let lib = Box::leak(Box::new(libloading::Library::new(&path).map_err(fail)?));
        let get_instance_proc_addr = *lib.get::<vk::PFN_vkGetInstanceProcAddr>(b"vk_icdGetInstanceProcAddr\0").map_err(fail)?;
        Ok(Entry::from_static_fn(ash::StaticFn { get_instance_proc_addr }))
    }
}

#[cfg(not(target_os = "macos"))]
fn load() -> Result<Entry, String> {
    // SAFETY: runs the initialisers of the Vulkan loader.
    unsafe { Entry::load() }.map_err(|e| format!("cannot load libvulkan: {e}"))
}

/// Entry, instance and physical device: independent of the window, so it can run early.
pub struct Boot {
    entry: Entry,
    instance: Instance,
    devices: Vec<(vk::PhysicalDevice, vk::PhysicalDeviceProperties)>,
}

impl Boot {
    pub fn new(display: RawDisplayHandle, choice: Choice) -> Result<Boot, String> {
        unsafe {
            let entry = load()?;
            let app = vk::ApplicationInfo::default().application_name(c"rutty").api_version(vk::API_VERSION_1_3);
            let exts = ash_window::enumerate_required_extensions(display).map_err(|e| e.to_string())?;
            let info = vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(exts);
            let instance = entry.create_instance(&info, None).map_err(|e| format!("no Vulkan driver: {e}"))?;
            let mut devices: Vec<_> = instance
                .enumerate_physical_devices()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|d| (d, instance.get_physical_device_properties(d)))
                .filter(|(_, p)| p.api_version >= vk::API_VERSION_1_3)
                .collect();
            devices.sort_by_key(|(_, p)| match p.device_type {
                vk::PhysicalDeviceType::DISCRETE_GPU if choice == Choice::Discrete => 0,
                vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                vk::PhysicalDeviceType::DISCRETE_GPU => 2,
                _ => 3,
            });
            if devices.is_empty() {
                return Err("no Vulkan 1.3 device".into());
            }
            Ok(Boot { entry, instance, devices })
        }
    }
}

fn barrier(
    img: vk::Image,
    from: (vk::ImageLayout, vk::PipelineStageFlags2, vk::AccessFlags2),
    to: (vk::ImageLayout, vk::PipelineStageFlags2, vk::AccessFlags2),
) -> vk::ImageMemoryBarrier2<'static> {
    vk::ImageMemoryBarrier2::default()
        .image(img)
        .old_layout(from.0)
        .src_stage_mask(from.1)
        .src_access_mask(from.2)
        .new_layout(to.0)
        .dst_stage_mask(to.1)
        .dst_access_mask(to.2)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .subresource_range(RANGE)
}

const RANGE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};
const LAYERS: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    mip_level: 0,
    base_array_layer: 0,
    layer_count: 1,
};

type State = (vk::ImageLayout, vk::PipelineStageFlags2, vk::AccessFlags2);
const UNDEFINED: State = (vk::ImageLayout::UNDEFINED, vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE);
const COPY_DST: State = (
    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_WRITE,
);
const COPY_SRC: State = (
    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_READ,
);
const SAMPLED: State = (
    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    vk::PipelineStageFlags2::FRAGMENT_SHADER,
    vk::AccessFlags2::SHADER_SAMPLED_READ,
);
const RENDER: State = (
    vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
    vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
);
const PRESENT: State = (vk::ImageLayout::PRESENT_SRC_KHR, vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE);

impl Gpu {
    pub fn new(boot: Boot, display: RawDisplayHandle, window: RawWindowHandle, size: (u32, u32)) -> Result<Gpu, String> {
        unsafe { Self::create(boot, display, window, size) }
    }

    unsafe fn create(boot: Boot, display: RawDisplayHandle, window: RawWindowHandle, size: (u32, u32)) -> Result<Gpu, String> {
        unsafe {
            let e = |r: vk::Result| format!("Vulkan setup failed: {r}");
            let Boot { entry, instance, devices } = boot;
            let surface = ash_window::create_surface(&entry, &instance, display, window, None).map_err(e)?;
            let surface_fn = khr::surface::Instance::new(&entry, &instance);
            let (phys, props, family) = devices
                .into_iter()
                .find_map(|(d, p)| {
                    let fams = instance.get_physical_device_queue_family_properties(d);
                    let f = (0..fams.len() as u32).find(|&i| {
                        fams[i as usize].queue_flags.contains(vk::QueueFlags::GRAPHICS)
                            && surface_fn.get_physical_device_surface_support(d, i, surface).unwrap_or(false)
                    })?;
                    Some((d, p, f))
                })
                .ok_or("no GPU can present to this window")?;

            let available = instance.enumerate_device_extension_properties(phys).map_err(e)?;
            let has = |n: &CStr| available.iter().any(|x| x.extension_name_as_c_str() == Ok(n));
            let incremental = has(khr::incremental_present::NAME);
            let mut exts = vec![khr::swapchain::NAME.as_ptr()];
            if incremental {
                exts.push(khr::incremental_present::NAME.as_ptr());
            }
            if has(khr::portability_subset::NAME) {
                exts.push(khr::portability_subset::NAME.as_ptr()); // MoltenVK: must be asked for if there
            }
            let prio = [1.0];
            let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&prio)];
            let mut f13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true).synchronization2(true);
            let info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .enabled_extension_names(&exts)
                .push_next(&mut f13);
            let dev = instance.create_device(phys, &info, None).map_err(e)?;
            let queue = dev.get_device_queue(family, 0);
            let mem = instance.get_physical_device_memory_properties(phys);

            // We blend in sRGB space like other terminals, so use a plain UNORM target.
            let formats = surface_fn.get_physical_device_surface_formats(phys, surface).map_err(e)?;
            let format = [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM]
                .iter()
                .find_map(|want| {
                    formats.iter().find(|f| f.format == *want && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR)
                })
                .copied()
                .ok_or("no 8-bit surface format")?;
            // Mailbox never blocks; frame callbacks still limit us to one frame per refresh.
            let modes = surface_fn.get_physical_device_surface_present_modes(phys, surface).map_err(e)?;
            let mode = if modes.contains(&vk::PresentModeKHR::MAILBOX) {
                vk::PresentModeKHR::MAILBOX
            } else {
                vk::PresentModeKHR::FIFO
            };

            // Descriptors and pipeline.
            let bind = |i, ty| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(i)
                    .descriptor_type(ty)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT)
            };
            let (ssbo, tex) = (vk::DescriptorType::STORAGE_BUFFER, vk::DescriptorType::SAMPLED_IMAGE);
            let binds = [bind(0, ssbo), bind(1, tex), bind(2, tex)];
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&binds);
            let set_layouts = [dev.create_descriptor_set_layout(&info, None).map_err(e)?; FRAMES];
            let push = [vk::PushConstantRange {
                stage_flags: vk::ShaderStageFlags::FRAGMENT,
                offset: 0,
                size: size_of::<Params>() as u32,
            }];
            let info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts[..1]).push_constant_ranges(&push);
            let layout = dev.create_pipeline_layout(&info, None).map_err(e)?;
            let spv = include_bytes!(concat!(env!("OUT_DIR"), "/shader.spv"));
            let opaque = vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA);
            let topology = vk::PrimitiveTopology::TRIANGLE_LIST;
            let pipeline = make_pipeline(&dev, spv, layout, format.format, topology, opaque).map_err(e)?;

            let sizes = [
                vk::DescriptorPoolSize { ty: ssbo, descriptor_count: FRAMES as u32 },
                vk::DescriptorPoolSize { ty: tex, descriptor_count: 2 * FRAMES as u32 },
            ];
            let info = vk::DescriptorPoolCreateInfo::default().max_sets(FRAMES as u32).pool_sizes(&sizes);
            let pool = dev.create_descriptor_pool(&info, None).map_err(e)?;
            let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&set_layouts);
            let sets = dev.allocate_descriptor_sets(&info).map_err(e)?;
            let info = vk::CommandPoolCreateInfo::default()
                .queue_family_index(family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
            let cmd_pool = dev.create_command_pool(&info, None).map_err(e)?;
            let info = vk::CommandBufferAllocateInfo::default().command_pool(cmd_pool).command_buffer_count(FRAMES as u32);
            let cmds = dev.allocate_command_buffers(&info).map_err(e)?;

            let atlas = [
                make_image(&dev, &mem, vk::Format::R8_UNORM, (MASK_SIZE as u32, MASK_SIZE as u32)).map_err(e)?,
                make_image(&dev, &mem, vk::Format::R8G8B8A8_UNORM, (COLOR_SIZE as u32, COLOR_SIZE as u32)).map_err(e)?,
            ];
            let mut frames = vec![];
            for i in 0..FRAMES {
                let fence = vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
                let q = vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(2);
                let f = Frame {
                    trash: Default::default(),
                    query: dev.create_query_pool(&q, None).map_err(e)?,
                    timed: false,
                    cmd: cmds[i],
                    fence: dev.create_fence(&fence, None).map_err(e)?,
                    acquired: dev.create_semaphore(&Default::default(), None).map_err(e)?,
                    set: sets[i],
                    cells: make_buffer(&dev, &mem, 256 << 10, vk::BufferUsageFlags::STORAGE_BUFFER).map_err(e)?,
                    staging: make_buffer(&dev, &mem, 256 << 10, vk::BufferUsageFlags::TRANSFER_SRC).map_err(e)?,
                };
                bind_cells(&dev, &f);
                for (k, a) in atlas.iter().enumerate() {
                    let ii = [vk::DescriptorImageInfo::default()
                        .image_view(a.view)
                        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
                    let w = vk::WriteDescriptorSet::default()
                        .dst_set(f.set)
                        .dst_binding(1 + k as u32)
                        .descriptor_type(tex)
                        .image_info(&ii);
                    dev.update_descriptor_sets(&[w], &[]);
                }
                frames.push(f);
            }

            let swap_fn = khr::swapchain::Device::new(&instance, &dev);
            let mut gpu = Gpu {
                gpu_ms: None,
                tick_ns: props.limits.timestamp_period,
                name: props.device_name_as_c_str().unwrap_or(c"?").to_string_lossy().into_owned(),
                _entry: entry,
                _instance: instance,
                dev,
                phys,
                mem,
                queue,
                surface_fn,
                surface,
                swap_fn,
                swapchain: vk::SwapchainKHR::null(),
                targets: vec![],
                format,
                mode,
                extent: vk::Extent2D::default(),
                pipeline,
                layout,
                blit: None,
                textures: HashMap::new(),
                frames,
                frame: 0,
                atlas,
                atlas_ready: false,
                incremental,
                fresh: true,
            };
            gpu.resize(size).map_err(e)?;
            Ok(gpu)
        }
    }

    pub fn resize(&mut self, (w, h): (u32, u32)) -> R<()> {
        unsafe {
            self.dev.device_wait_idle()?;
            let caps = self.surface_fn.get_physical_device_surface_capabilities(self.phys, self.surface)?;
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D {
                    width: w.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: h.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };
            let max = if caps.max_image_count == 0 { u32::MAX } else { caps.max_image_count };
            // Copy-source is only for --screenshot, but costs nothing where supported.
            let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT
                | (caps.supported_usage_flags & vk::ImageUsageFlags::TRANSFER_SRC);
            let info = vk::SwapchainCreateInfoKHR::default()
                .surface(self.surface)
                .min_image_count((caps.min_image_count + 1).max(3).min(max))
                .image_format(self.format.format)
                .image_color_space(self.format.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(usage)
                .pre_transform(caps.current_transform)
                .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                .present_mode(self.mode)
                .clipped(true)
                .old_swapchain(self.swapchain);
            let new = self.swap_fn.create_swapchain(&info, None)?;
            for t in self.targets.drain(..) {
                self.dev.destroy_image_view(t.view, None);
                self.dev.destroy_semaphore(t.rendered, None);
            }
            self.swap_fn.destroy_swapchain(self.swapchain, None);
            self.swapchain = new;
            self.extent = extent;
            self.fresh = true;
            for img in self.swap_fn.get_swapchain_images(new)? {
                self.targets.push(Target {
                    img,
                    view: make_view(&self.dev, img, self.format.format)?,
                    rendered: self.dev.create_semaphore(&Default::default(), None)?,
                    pending: None,
                });
            }
            Ok(())
        }
    }

    /// Pictures as they were uploaded, for somebody who goes on with them. Waits for the GPU.
    pub fn read_back(&mut self, keys: &[u64]) -> R<Vec<(u64, Vec<u8>)>> {
        let mut out = vec![];
        // SAFETY: nothing else is running once the device is idle, and both frames start over later.
        unsafe {
            let dev = &self.dev;
            dev.device_wait_idle()?;
            let f = &self.frames[self.frame];
            for (key, t) in keys.iter().filter_map(|k| Some((*k, self.textures.get(k)?))) {
                let size = t.size.0 as usize * t.size.1 as usize * 4;
                let buf = make_buffer(dev, &self.mem, size, vk::BufferUsageFlags::TRANSFER_DST)?;
                dev.begin_command_buffer(f.cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
                let sync = |b: vk::ImageMemoryBarrier2| dev.cmd_pipeline_barrier2(f.cmd, &vk::DependencyInfo::default().image_memory_barriers(&[b]));
                sync(barrier(t.image.img, SAMPLED, COPY_SRC));
                let extent = vk::Extent3D { width: t.size.0, height: t.size.1, depth: 1 };
                let region = vk::BufferImageCopy { image_subresource: LAYERS, image_extent: extent, ..Default::default() };
                dev.cmd_copy_image_to_buffer(f.cmd, t.image.img, COPY_SRC.0, buf.buf, &[region]);
                sync(barrier(t.image.img, COPY_SRC, SAMPLED));
                dev.end_command_buffer(f.cmd)?;
                let cmd = [vk::CommandBufferSubmitInfo::default().command_buffer(f.cmd)];
                dev.queue_submit2(self.queue, &[vk::SubmitInfo2::default().command_buffer_infos(&cmd)], vk::Fence::null())?;
                dev.device_wait_idle()?;
                out.push((key, std::slice::from_raw_parts(buf.ptr, size).to_vec()));
                free_buffer(dev, &buf);
            }
        }
        Ok(out)
    }

    /// Render and present. `damage` is what differs from the last frame; None for everything.
    /// Only the parts of the swapchain image that are out of date get drawn.
    /// Returns false if the swapchain was out of date and nothing was shown.
    pub fn draw(
        &mut self,
        params: &Params,
        cells: &[Cell],
        stale: &mut [u8],
        atlas: &mut Atlas,
        pictures: &mut Pictures,
        damage: Option<&[Span]>,
        shot: Option<&str>,
        before_present: impl FnOnce(),
    ) -> R<bool> {
        // Metal does not promise that an image still has what was drawn on it before.
        let damage = damage.filter(|_| cfg!(not(target_os = "macos")));
        unsafe {
            let dev = &self.dev;
            let f = &mut self.frames[self.frame];
            dev.wait_for_fences(&[f.fence], true, u64::MAX)?;
            f.trash.0.drain(..).for_each(|b| free_buffer(dev, &b));
            f.trash.1.drain(..).for_each(|t| free_texture(dev, &t));
            if let (true, Some(times)) = (std::mem::take(&mut f.timed), &mut self.gpu_ms) {
                let mut t = [0u64; 2];
                if dev.get_query_pool_results(f.query, 0, &mut t, vk::QueryResultFlags::TYPE_64).is_ok() {
                    times.push(t[1].wrapping_sub(t[0]) as f32 * self.tick_ns / 1e6);
                }
            }
            let index = match self.swap_fn.acquire_next_image(self.swapchain, u64::MAX, f.acquired, vk::Fence::null()) {
                Ok((i, _)) => i,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => return Ok(false),
                Err(e) => return Err(e),
            };
            dev.reset_fences(&[f.fence])?;
            for t in &mut self.targets {
                match (&mut t.pending, damage) {
                    (Some(p), Some(d)) if p.len() == d.len() => p.iter_mut().zip(d).for_each(|(p, d)| widen(p, *d)),
                    (p, _) => *p = None,
                }
            }
            let t = &mut self.targets[index as usize];
            let pending = t.pending.replace(vec![CLEAN; params.grid[1] as usize]);

            // Copy only the rows this frame's buffer has not seen yet.
            let bytes = size_of_val(cells);
            let bit = 1u8 << self.frame;
            if bytes > f.cells.size {
                free_buffer(dev, &f.cells);
                f.cells = make_buffer(dev, &self.mem, bytes.next_power_of_two(), vk::BufferUsageFlags::STORAGE_BUFFER)?;
                bind_cells(dev, f);
                stale.iter_mut().for_each(|s| *s |= bit);
            }
            let cols = params.grid[0] as usize;
            for (r, s) in stale.iter_mut().enumerate().filter(|(_, s)| **s & bit != 0) {
                *s &= !bit;
                let row = &cells[r * cols..][..cols];
                let dst = f.cells.ptr.cast::<Cell>().add(r * cols);
                std::ptr::copy_nonoverlapping(row.as_ptr(), dst, cols);
            }

            dev.begin_command_buffer(
                f.cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let sync = |b: &[vk::ImageMemoryBarrier2]| {
                dev.cmd_pipeline_barrier2(f.cmd, &vk::DependencyInfo::default().image_memory_barriers(b))
            };

            if self.gpu_ms.is_some() {
                dev.cmd_reset_query_pool(f.cmd, f.query, 0, 2);
                dev.cmd_write_timestamp2(f.cmd, vk::PipelineStageFlags2::TOP_OF_PIPE, f.query, 0);
            }

            // New glyphs.
            if !atlas.uploads.is_empty() || !self.atlas_ready {
                if atlas.bytes.len() > f.staging.size {
                    free_buffer(dev, &f.staging);
                    let size = atlas.bytes.len().next_power_of_two();
                    f.staging = make_buffer(dev, &self.mem, size, vk::BufferUsageFlags::TRANSFER_SRC)?;
                }
                std::ptr::copy_nonoverlapping(atlas.bytes.as_ptr(), f.staging.ptr, atlas.bytes.len());
                let from = if self.atlas_ready { SAMPLED } else { UNDEFINED };
                self.atlas_ready = true;
                sync(&self.atlas.each_ref().map(|a| barrier(a.img, from, COPY_DST)));
                for (k, a) in self.atlas.iter().enumerate() {
                    let regions: Vec<_> = atlas.uploads.iter().filter(|u| u.color as usize == k).map(|u| {
                        let [w, h] = params.cell;
                        let (x, y) = (u.slot & 255, u.slot >> 8);
                        vk::BufferImageCopy {
                            buffer_offset: u.offset as u64,
                            image_subresource: LAYERS,
                            image_offset: vk::Offset3D { x: x as i32 * w, y: y as i32 * h, z: 0 },
                            image_extent: vk::Extent3D { width: w as u32, height: h as u32, depth: 1 },
                            ..Default::default()
                        }
                    }).collect();
                    if !regions.is_empty() {
                        dev.cmd_copy_buffer_to_image(f.cmd, f.staging.buf, a.img, COPY_DST.0, &regions);
                    }
                }
                sync(&self.atlas.each_ref().map(|a| barrier(a.img, COPY_DST, SAMPLED)));
                atlas.uploads.clear();
                atlas.bytes.clear();
            }

            for u in pictures.uploads.drain(..) {
                if self.blit.is_none() {
                    self.blit = Some(make_blit(dev, self.format.format)?);
                }
                let Some(b) = &self.blit else { continue };
                // Too little memory for one picture is no reason to stop.
                let Ok(staging) = make_buffer(dev, &self.mem, u.data.len(), vk::BufferUsageFlags::TRANSFER_SRC) else { continue };
                let Ok(t) = make_texture(dev, &self.mem, b.sets, (u.w, u.h)) else {
                    free_buffer(dev, &staging);
                    continue;
                };
                std::ptr::copy_nonoverlapping(u.data.as_ptr(), staging.ptr, u.data.len());
                sync(&[barrier(t.image.img, UNDEFINED, COPY_DST)]);
                let extent = vk::Extent3D { width: u.w, height: u.h, depth: 1 };
                let region = vk::BufferImageCopy { image_subresource: LAYERS, image_extent: extent, ..Default::default() };
                dev.cmd_copy_buffer_to_image(f.cmd, staging.buf, t.image.img, COPY_DST.0, &[region]);
                sync(&[barrier(t.image.img, COPY_DST, SAMPLED)]);
                f.trash.0.push(staging);
                f.trash.1.extend(self.textures.insert(u.key, t));
            }
            f.trash.1.extend(pictures.freed.drain(..).filter_map(|k| self.textures.remove(&k)));

            // Leaving PRESENT_SRC keeps the image's old contents; UNDEFINED discards them.
            let layout = if pending.is_some() { PRESENT.0 } else { vk::ImageLayout::UNDEFINED };
            let start = (layout, RENDER.1, vk::AccessFlags2::NONE);
            let target = (RENDER.0, RENDER.1, RENDER.2 | vk::AccessFlags2::COLOR_ATTACHMENT_READ);
            sync(&[barrier(t.img, start, target)]);
            let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: self.extent };
            let att = [vk::RenderingAttachmentInfo::default()
                .image_view(t.view)
                .image_layout(RENDER.0)
                .load_op(if pending.is_some() { vk::AttachmentLoadOp::LOAD } else { vk::AttachmentLoadOp::DONT_CARE })
                .store_op(vk::AttachmentStoreOp::STORE)];
            let info = vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&att);
            dev.cmd_begin_rendering(f.cmd, &info);
            dev.cmd_bind_pipeline(f.cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
            dev.cmd_bind_descriptor_sets(f.cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[f.set], &[]);
            let (w, h) = (self.extent.width as f32, self.extent.height as f32);
            dev.cmd_set_viewport(f.cmd, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w, height: h, min_depth: 0.0, max_depth: 1.0 }]);
            let raw = std::slice::from_raw_parts((params as *const Params).cast::<u8>(), size_of::<Params>());
            dev.cmd_push_constants(f.cmd, self.layout, vk::ShaderStageFlags::FRAGMENT, 0, raw);
            let areas = pending.as_deref().map_or(vec![area], |p| rects(p, params, self.extent));
            for a in &areas {
                dev.cmd_set_scissor(f.cmd, 0, &[*a]);
                dev.cmd_draw(f.cmd, 3, 1, 0, 0);
            }
            if let Some(b) = self.blit.as_ref().filter(|_| !pictures.draws.is_empty()) {
                dev.cmd_bind_pipeline(f.cmd, vk::PipelineBindPoint::GRAPHICS, b.pipeline);
                let grid = [0, 1].map(|i| (params.pad[i] + params.grid[i] * params.cell[i]) as f32);
                for d in &pictures.draws {
                    let Some(t) = self.textures.get(&d.key) else { continue };
                    let dst = [d.dst[0] + params.pad[0] as f32, d.dst[1] + params.pad[1] as f32, d.dst[2], d.dst[3]];
                    let p = ImageParams { dst, src: d.src, screen: [w, h], _pad: [0.0; 2] };
                    let raw = std::slice::from_raw_parts((&raw const p).cast::<u8>(), size_of::<ImageParams>());
                    dev.cmd_push_constants(f.cmd, b.layout, vk::ShaderStageFlags::VERTEX, 0, raw);
                    dev.cmd_bind_descriptor_sets(f.cmd, vk::PipelineBindPoint::GRAPHICS, b.layout, 0, &[t.set], &[]);
                    for a in &areas {
                        // Only where the text below was just redrawn, and never outside the grid.
                        let lo = [a.offset.x as f32, a.offset.y as f32];
                        let hi = [lo[0] + a.extent.width as f32, lo[1] + a.extent.height as f32];
                        let x = [dst[0].floor().max(lo[0]), (dst[0] + dst[2]).ceil().min(hi[0]).min(grid[0]).min(w)];
                        let y = [dst[1].floor().max(lo[1]), (dst[1] + dst[3]).ceil().min(hi[1]).min(grid[1]).min(h)];
                        if x[0] < x[1] && y[0] < y[1] {
                            dev.cmd_set_scissor(f.cmd, 0, &[vk::Rect2D {
                                offset: vk::Offset2D { x: x[0] as i32, y: y[0] as i32 },
                                extent: vk::Extent2D { width: (x[1] - x[0]) as u32, height: (y[1] - y[0]) as u32 },
                            }]);
                            dev.cmd_draw(f.cmd, 4, 1, 0, 0);
                        }
                    }
                }
            }
            dev.cmd_end_rendering(f.cmd);

            let mut readback = None;
            if shot.is_some() {
                let size = (self.extent.width * self.extent.height * 4) as usize;
                let buf = make_buffer(dev, &self.mem, size, vk::BufferUsageFlags::TRANSFER_DST)?;
                sync(&[barrier(t.img, RENDER, COPY_SRC)]);
                let region = vk::BufferImageCopy {
                    image_subresource: LAYERS,
                    image_extent: self.extent.into(),
                    ..Default::default()
                };
                dev.cmd_copy_image_to_buffer(f.cmd, t.img, COPY_SRC.0, buf.buf, &[region]);
                sync(&[barrier(t.img, COPY_SRC, PRESENT)]);
                readback = Some(buf);
            } else {
                sync(&[barrier(t.img, RENDER, PRESENT)]);
            }
            if self.gpu_ms.is_some() {
                dev.cmd_write_timestamp2(f.cmd, vk::PipelineStageFlags2::ALL_COMMANDS, f.query, 1);
                f.timed = true;
            }
            dev.end_command_buffer(f.cmd)?;

            let sem = |s, stage| [vk::SemaphoreSubmitInfo::default().semaphore(s).stage_mask(stage)];
            // When timing, start the clock only once the image is ours, not while queued for it.
            let stage = if self.gpu_ms.is_some() { vk::PipelineStageFlags2::ALL_COMMANDS } else { RENDER.1 };
            let wait = sem(f.acquired, stage);
            let signal = sem(t.rendered, vk::PipelineStageFlags2::ALL_COMMANDS);
            let cmd = [vk::CommandBufferSubmitInfo::default().command_buffer(f.cmd)];
            let submit = vk::SubmitInfo2::default()
                .wait_semaphore_infos(&wait)
                .signal_semaphore_infos(&signal)
                .command_buffer_infos(&cmd);
            dev.queue_submit2(self.queue, &[submit], f.fence)?;
            if let (Some(buf), Some(path)) = (readback, shot) {
                dev.wait_for_fences(&[f.fence], true, u64::MAX)?;
                save_ppm(path, self.extent, self.format.format, std::slice::from_raw_parts(buf.ptr, buf.size));
                free_buffer(dev, &buf);
            }

            before_present();
            let changed = damage.map_or(vec![area], |d| rects(d, params, self.extent));
            let layers: Vec<_> = changed.iter().map(|r| vk::RectLayerKHR { offset: r.offset, extent: r.extent, layer: 0 }).collect();
            let regions = [vk::PresentRegionKHR::default().rectangles(&layers)];
            let mut inc = vk::PresentRegionsKHR::default().regions(&regions);
            let (wait, chains, images) = ([t.rendered], [self.swapchain], [index]);
            let mut info = vk::PresentInfoKHR::default().wait_semaphores(&wait).swapchains(&chains).image_indices(&images);
            if self.incremental && !self.fresh && !layers.is_empty() {
                info = info.push_next(&mut inc);
            }
            self.fresh = false;
            self.frame = (self.frame + 1) % FRAMES;
            match self.swap_fn.queue_present(self.queue, &info) {
                Ok(_) => Ok(true),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(false),
                Err(e) => Err(e),
            }
        }
    }
}

/// Pixel rectangles for changed spans; neighbouring rows with the same columns share one.
fn rects(spans: &[Span], p: &Params, max: vk::Extent2D) -> Vec<vk::Rect2D> {
    let mut out: Vec<vk::Rect2D> = vec![];
    let mut prev = CLEAN;
    for (r, &s) in spans.iter().enumerate() {
        if s.0 < s.1 {
            let (x, y) = (p.pad[0] + s.0 as i32 * p.cell[0], p.pad[1] + r as i32 * p.cell[1]);
            let w = ((s.1 - s.0) as u32 * p.cell[0] as u32).min(max.width.saturating_sub(x as u32));
            let h = (p.cell[1] as u32).min(max.height.saturating_sub(y as u32));
            match out.last_mut() {
                Some(l) if prev == s => l.extent.height += h,
                _ if w > 0 && h > 0 => out.push(vk::Rect2D {
                    offset: vk::Offset2D { x, y },
                    extent: vk::Extent2D { width: w, height: h },
                }),
                _ => {}
            }
        }
        prev = s;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rects_merge_and_clip() {
        let p = Params { cell: [10, 20], pad: [2, 2], ..Default::default() };
        let max = vk::Extent2D { width: 100, height: 75 };
        let r = rects(&[(0, 3), (0, 3), CLEAN, (5, 12)], &p, max);
        let flat: Vec<_> = r.iter().map(|r| (r.offset.x, r.offset.y, r.extent.width, r.extent.height)).collect();
        assert_eq!(flat, [(2, 2, 30, 40), (52, 62, 48, 13)]);
    }
}

impl Drop for Gpu {
    /// The process is about to exit, so the driver reclaims everything else; only the
    /// swapchain and surface must go before the window does.
    fn drop(&mut self) {
        unsafe {
            let _ = self.dev.device_wait_idle();
            self.swap_fn.destroy_swapchain(self.swapchain, None);
            self.surface_fn.destroy_surface(self.surface, None);
        }
    }
}

unsafe fn free_texture(dev: &Device, t: &Texture) {
    unsafe {
        dev.destroy_descriptor_pool(t.pool, None);
        free_image(dev, &t.image);
    }
}

unsafe fn free_image(dev: &Device, i: &Image) {
    unsafe {
        dev.destroy_image_view(i.view, None);
        dev.destroy_image(i.img, None);
        dev.free_memory(i.mem, None);
    }
}

unsafe fn make_texture(
    dev: &Device,
    mem: &vk::PhysicalDeviceMemoryProperties,
    layout: vk::DescriptorSetLayout,
    size: (u32, u32),
) -> R<Texture> {
    unsafe {
        let image = make_image(dev, mem, vk::Format::R8G8B8A8_UNORM, size)?;
        let sizes = [vk::DescriptorType::SAMPLED_IMAGE, vk::DescriptorType::SAMPLER]
            .map(|ty| vk::DescriptorPoolSize { ty, descriptor_count: 1 });
        let info = vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes);
        let pool = dev.create_descriptor_pool(&info, None).inspect_err(|_| free_image(dev, &image))?;
        let layouts = [layout];
        let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts);
        let mut t = Texture { size, image, pool, set: vk::DescriptorSet::null() };
        t.set = dev.allocate_descriptor_sets(&info).inspect_err(|_| free_texture(dev, &t))?[0];
        let ii = [vk::DescriptorImageInfo::default().image_view(t.image.view).image_layout(SAMPLED.0)];
        let w = vk::WriteDescriptorSet::default()
            .dst_set(t.set)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&ii);
        dev.update_descriptor_sets(&[w], &[]);
        Ok(t)
    }
}

unsafe fn make_blit(dev: &Device, format: vk::Format) -> R<Blit> {
    unsafe {
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        let sampler = [dev.create_sampler(&info, None)?];
        let bind = |i, ty| {
            let b = vk::DescriptorSetLayoutBinding::default().binding(i).descriptor_type(ty).descriptor_count(1);
            b.stage_flags(vk::ShaderStageFlags::FRAGMENT)
        };
        let binds = [
            bind(0, vk::DescriptorType::SAMPLED_IMAGE),
            bind(1, vk::DescriptorType::SAMPLER).immutable_samplers(&sampler),
        ];
        let sets = dev.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&binds), None)?;
        let push = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::VERTEX,
            offset: 0,
            size: size_of::<ImageParams>() as u32,
        }];
        let layouts = [sets];
        let info = vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts).push_constant_ranges(&push);
        let layout = dev.create_pipeline_layout(&info, None)?;
        let spv = include_bytes!(concat!(env!("OUT_DIR"), "/image.spv"));
        let blend = vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::ONE)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA);
        let pipeline = make_pipeline(dev, spv, layout, format, vk::PrimitiveTopology::TRIANGLE_STRIP, blend)?;
        Ok(Blit { pipeline, layout, sets })
    }
}

unsafe fn make_pipeline(
    dev: &Device,
    spv: &[u8],
    layout: vk::PipelineLayout,
    format: vk::Format,
    topology: vk::PrimitiveTopology,
    blend: vk::PipelineColorBlendAttachmentState,
) -> R<vk::Pipeline> {
    unsafe {
        let words = ash::util::read_spv(&mut std::io::Cursor::new(spv)).unwrap();
        let module = dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)?;
        let stage = |s, n| vk::PipelineShaderStageCreateInfo::default().stage(s).module(module).name(n);
        let stages = [stage(vk::ShaderStageFlags::VERTEX, c"vs"), stage(vk::ShaderStageFlags::FRAGMENT, c"fs")];
        let vi = vk::PipelineVertexInputStateCreateInfo::default();
        let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
        let vp = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let rs = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
        let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let att = [blend];
        let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&att);
        let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let fmts = [format];
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&fmts);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vi)
            .input_assembly_state(&ia)
            .viewport_state(&vp)
            .rasterization_state(&rs)
            .multisample_state(&ms)
            .color_blend_state(&cb)
            .dynamic_state(&dy)
            .layout(layout)
            .push_next(&mut rendering);
        let pipeline = dev
            .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
            .map_err(|(_, r)| r)?[0];
        dev.destroy_shader_module(module, None);
        Ok(pipeline)
    }
}

unsafe fn bind_cells(dev: &Device, f: &Frame) {
    let bi = [vk::DescriptorBufferInfo { buffer: f.cells.buf, offset: 0, range: vk::WHOLE_SIZE }];
    let w = vk::WriteDescriptorSet::default()
        .dst_set(f.set)
        .dst_binding(0)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .buffer_info(&bi);
    unsafe { dev.update_descriptor_sets(&[w], &[]) };
}

unsafe fn allocate(
    dev: &Device,
    mem: &vk::PhysicalDeviceMemoryProperties,
    req: vk::MemoryRequirements,
    prefs: &[vk::MemoryPropertyFlags],
) -> R<vk::DeviceMemory> {
    for &want in prefs {
        for i in 0..mem.memory_type_count {
            if req.memory_type_bits >> i & 1 == 1 && mem.memory_types[i as usize].property_flags.contains(want) {
                let info = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(i);
                if let Ok(m) = unsafe { dev.allocate_memory(&info, None) } {
                    return Ok(m);
                }
            }
        }
    }
    Err(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)
}

unsafe fn make_buffer(
    dev: &Device,
    mem: &vk::PhysicalDeviceMemoryProperties,
    size: usize,
    usage: vk::BufferUsageFlags,
) -> R<Buffer> {
    use vk::MemoryPropertyFlags as M;
    unsafe {
        let buf = dev.create_buffer(&vk::BufferCreateInfo::default().size(size as u64).usage(usage), None)?;
        let host = M::HOST_VISIBLE | M::HOST_COHERENT;
        let first = match usage {
            vk::BufferUsageFlags::STORAGE_BUFFER => host | M::DEVICE_LOCAL, // written once, read by every pixel
            vk::BufferUsageFlags::TRANSFER_DST => host | M::HOST_CACHED,
            _ => host,
        };
        let m = allocate(dev, mem, dev.get_buffer_memory_requirements(buf), &[first, host])?;
        dev.bind_buffer_memory(buf, m, 0)?;
        let ptr = dev.map_memory(m, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?.cast();
        Ok(Buffer { buf, mem: m, ptr, size })
    }
}

unsafe fn free_buffer(dev: &Device, b: &Buffer) {
    unsafe {
        dev.destroy_buffer(b.buf, None);
        dev.free_memory(b.mem, None);
    }
}

unsafe fn make_view(dev: &Device, img: vk::Image, format: vk::Format) -> R<vk::ImageView> {
    let info = vk::ImageViewCreateInfo::default()
        .image(img)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(format)
        .subresource_range(RANGE);
    unsafe { dev.create_image_view(&info, None) }
}

unsafe fn make_image(dev: &Device, mem: &vk::PhysicalDeviceMemoryProperties, format: vk::Format, (width, height): (u32, u32)) -> R<Image> {
    unsafe {
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D { width, height, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC);
        let img = dev.create_image(&info, None)?;
        let prefs = [vk::MemoryPropertyFlags::DEVICE_LOCAL, vk::MemoryPropertyFlags::empty()];
        let m = allocate(dev, mem, dev.get_image_memory_requirements(img), &prefs)?;
        dev.bind_image_memory(img, m, 0)?;
        Ok(Image { img, mem: m, view: make_view(dev, img, format)? })
    }
}

fn save_ppm(path: &str, e: vk::Extent2D, format: vk::Format, px: &[u8]) {
    let mut out = format!("P6\n{} {}\n255\n", e.width, e.height).into_bytes();
    let bgr = format == vk::Format::B8G8R8A8_UNORM;
    for p in px.chunks_exact(4).take((e.width * e.height) as usize) {
        out.extend_from_slice(&if bgr { [p[2], p[1], p[0]] } else { [p[0], p[1], p[2]] });
    }
    if let Err(e) = std::fs::write(path, out) {
        eprintln!("rutty: cannot write {path}: {e}");
    }
}

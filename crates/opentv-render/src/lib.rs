pub mod renderer;
pub mod scene_collector;

pub use renderer::{TvRenderer, VIRTUAL_TV_HEIGHT, VIRTUAL_TV_WIDTH};
pub use scene_collector::{
    FrameBatch, ImageItem, InspectorStats, QuadInstance, TextItem, collect_frame,
};

#[cfg(test)]
mod tests {
    #[test]
    fn wgsl_sdf_shader_compiles_on_gpu() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return; // Skip if running in headless CI without GPU
        };
        let (device, _queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let _quad_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test-sdf-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let _bg_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test-backdrop-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("backdrop_shader.wgsl").into()),
        });
        let _img_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test-image-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("image_shader.wgsl").into()),
        });
    }
}

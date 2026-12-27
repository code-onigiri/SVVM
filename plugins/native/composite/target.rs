use super::{Gpu, ResidentTexture, Vertex};
use std::sync::{Arc, mpsc};
use wgpu::util::DeviceExt;

pub(super) struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    stride: u32,
    vertex: Option<wgpu::Buffer>,
}

impl Target {
    pub(super) fn new(gpu: &Gpu, width: u32, height: u32) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: stride as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            texture,
            view,
            readback,
            stride,
            vertex: None,
        }
    }


    pub(super) fn draw(
        &mut self,
        gpu: &Gpu,
        background: u32,
        vertices: &[[Vertex; 4]],
        textures: &[Arc<ResidentTexture>],
    ) -> Option<()> {
        // After the first draw the readback stays mapped; failed targets are discarded.
        if self.vertex.is_some() {
            self.readback.unmap();
        }
        let bytes = bytemuck::cast_slice(vertices);
        let vertex = match &self.vertex {
            Some(buffer) if buffer.size() >= bytes.len() as u64 => {
                gpu.queue.write_buffer(buffer, 0, bytes);
                buffer
            }
            _ => self.vertex.insert(gpu.device.create_buffer_init(
                &wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: bytes,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                },
            )),
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let alpha = background >> 24;
            let premultiply = |channel: u32| f64::from(((channel & 255) * alpha + 127) / 255) / 255.;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: premultiply(background >> 16),
                            g: premultiply(background >> 8),
                            b: premultiply(background),
                            // CPU preview flattens the background onto black.
                            a: 1.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&gpu.pipeline);
            pass.set_vertex_buffer(0, vertex.slice(..));
            for (i, texture) in textures.iter().enumerate() {
                let super::Storage::Hardware(bind) = &texture.storage else { return None };
                pass.set_bind_group(0, bind, &[]);
                let start = i as u32 * 4;
                pass.draw(start..start + 4, 0..1);
            }
        }
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    bytes_per_row: Some(self.stride),
                    ..Default::default()
                },
            },
            self.texture.size(),
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        self.readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        gpu.device.poll(wgpu::PollType::WaitForSubmissionIndex(submission)).ok()?;
        rx.recv().ok()?.ok()
    }

    pub(super) fn pixels(&self) -> Vec<u8> {
        let mapped = self.readback.slice(..).get_mapped_range();
        let row_bytes = self.texture.width() as usize * 4;
        if row_bytes == self.stride as usize {
            return mapped.to_vec();
        }
        let mut bgra = Vec::with_capacity(row_bytes * self.texture.height() as usize);
        for row in mapped.chunks_exact(self.stride as usize) {
            bgra.extend_from_slice(&row[..row_bytes]);
        }
        bgra
    }
}

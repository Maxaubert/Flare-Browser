//! D3D11: the captured page goes in as a texture, the glass comes out in a premultiplied composition swapchain.

use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const HLSL: &str = include_str!("glass.hlsl");

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Shape {
    pub rect: [f32; 4],
    pub lens: [f32; 4],
    pub look: [f32; 4],
    pub tint: [f32; 4],
    pub screen: [f32; 4],
}

impl Shape {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let [rx, ry, w, h] = self.rect;
        x >= rx && y >= ry && x < rx + w && y < ry + h
    }
}

struct Target {
    tex: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    rtv: ID3D11RenderTargetView,
}

pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub swapchain: IDXGISwapChain1,
    pub adapter: String,
    size: (u32, u32),
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    vs_full: ID3D11VertexShader,
    ps_blur: ID3D11PixelShader,
    cbuf: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    sharp: Target,
    half: Target,
    blur_a: Target,
    blur_b: Target,
    ps_chrome: ID3D11PixelShader,
    /// The app's own chrome: premultiplied RGBA, drawn 1:1 above the glass.
    chrome: ID3D11Texture2D,
    chrome_srv: ID3D11ShaderResourceView,
    /// Off until the first chrome frame is uploaded.
    has_chrome: bool,
    timers: Vec<[ID3D11Query; 3]>,
    next_timer: usize,
    /// GPU time of each finished pass, in ms.
    pub gpu_ms: Vec<f64>,
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let mut code = None;
    let mut errors = None;
    // SAFETY: the source slice outlives the call; the out pointers are ours.
    let done = unsafe {
        D3DCompile(
            HLSL.as_ptr().cast(),
            HLSL.len(),
            s!("glass.hlsl"),
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let (Err(_), Some(e)) = (&done, &errors) {
        // SAFETY: the blob holds `GetBufferSize` bytes of text.
        let text = unsafe {
            std::slice::from_raw_parts(e.GetBufferPointer().cast::<u8>(), e.GetBufferSize())
        };
        eprintln!("shader: {}", String::from_utf8_lossy(text));
    }
    done?;
    let code = code.expect("compiled shader");
    // SAFETY: as above, for the byte code.
    Ok(unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
            .to_vec()
    })
}

fn texture(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    usage: D3D11_USAGE,
    bind: u32,
    cpu: u32,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    };
    let mut tex = None;
    // SAFETY: a plain texture with no initial data.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
    Ok(tex.expect("texture"))
}

fn target(device: &ID3D11Device, w: u32, h: u32) -> Result<Target> {
    let bind = (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32;
    let tex = texture(device, w, h, D3D11_USAGE_DEFAULT, bind, 0)?;
    let (mut srv, mut rtv) = (None, None);
    // SAFETY: views of the whole texture made just above.
    unsafe {
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        device.CreateRenderTargetView(&tex, None, Some(&mut rtv))?;
    }
    Ok(Target {
        tex,
        srv: srv.expect("srv"),
        rtv: rtv.expect("rtv"),
    })
}

/// Copies a texture to the CPU and returns it as RGBA rows.
pub fn read_back(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
) -> Result<(u32, u32, Vec<u8>)> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: fills the description of a live texture.
    unsafe { tex.GetDesc(&mut desc) };
    let (w, h) = (desc.Width, desc.Height);
    let staging = texture(
        device,
        w,
        h,
        D3D11_USAGE_STAGING,
        0,
        D3D11_CPU_ACCESS_READ.0 as u32,
    )?;
    let mut out = vec![0u8; (w * h * 4) as usize];
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: same size and format; each mapped row holds at least `w * 4` bytes.
    unsafe {
        context.CopyResource(&staging, tex);
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        for y in 0..h as usize {
            let row = std::slice::from_raw_parts(
                map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                w as usize * 4,
            );
            let dst = &mut out[y * w as usize * 4..][..w as usize * 4];
            for (d, s) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(row.as_chunks::<4>().0)
            {
                d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
            }
        }
        context.Unmap(&staging, 0);
    }
    Ok((w, h, out))
}

impl Gpu {
    pub fn new(w: u32, h: u32) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        // SAFETY: a plain hardware device with BGRA support (what Composition and capture need).
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = device.expect("device");
        let context: ID3D11DeviceContext = context.expect("context");
        // SAFETY: the DXGI objects behind a live device.
        let (factory, adapter) = unsafe {
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let name = adapter.GetDesc()?.Description;
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            (
                adapter.GetParent::<IDXGIFactory2>()?,
                String::from_utf16_lossy(&name[..end]),
            )
        };
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Scaling: DXGI_SCALING_STRETCH,
            ..Default::default()
        };
        // SAFETY: the description is complete and the device is live.
        let swapchain = unsafe { factory.CreateSwapChainForComposition(&device, &desc, None)? };

        let vs_code = compile(s!("vs"), s!("vs_5_0"))?;
        let ps_code = compile(s!("ps"), s!("ps_5_0"))?;
        let vsf_code = compile(s!("vsFull"), s!("vs_5_0"))?;
        let psb_code = compile(s!("psBlur"), s!("ps_5_0"))?;
        let psc_code = compile(s!("psChrome"), s!("ps_5_0"))?;
        let mut ps_chrome = None;
        let chrome = chrome_texture(&device, w, h, false)?;
        let mut chrome_srv = None;
        let (mut vs, mut ps, mut vs_full, mut ps_blur) = (None, None, None, None);
        let (mut cbuf, mut sampler, mut blend) = (None, None, None);
        // SAFETY: byte code from the compiler, complete descriptions.
        unsafe {
            device.CreateVertexShader(&vs_code, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_code, None, Some(&mut ps))?;
            device.CreateVertexShader(&vsf_code, None, Some(&mut vs_full))?;
            device.CreatePixelShader(&psb_code, None, Some(&mut ps_blur))?;
            device.CreatePixelShader(&psc_code, None, Some(&mut ps_chrome))?;
            device.CreateShaderResourceView(&chrome, None, Some(&mut chrome_srv))?;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Shape>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cbuf),
            )?;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_MIRROR,
                    AddressV: D3D11_TEXTURE_ADDRESS_MIRROR,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            let mut b = D3D11_BLEND_DESC::default();
            b.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            device.CreateBlendState(&b, Some(&mut blend))?;
        }
        let mut timers = Vec::new();
        for _ in 0..8 {
            let make = |kind| -> Result<ID3D11Query> {
                let mut q = None;
                // SAFETY: a plain query.
                unsafe {
                    device.CreateQuery(
                        &D3D11_QUERY_DESC {
                            Query: kind,
                            MiscFlags: 0,
                        },
                        Some(&mut q),
                    )?;
                }
                Ok(q.expect("query"))
            };
            timers.push([
                make(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
                make(D3D11_QUERY_TIMESTAMP)?,
                make(D3D11_QUERY_TIMESTAMP)?,
            ]);
        }
        Ok(Gpu {
            sharp: target(&device, w, h)?,
            half: target(&device, w / 2, h / 2)?,
            blur_a: target(&device, w / 2, h / 2)?,
            blur_b: target(&device, w / 2, h / 2)?,
            ps_chrome: ps_chrome.expect("ps"),
            chrome,
            chrome_srv: chrome_srv.expect("srv"),
            has_chrome: false,
            device,
            context,
            swapchain,
            adapter,
            size: (w, h),
            vs: vs.expect("vs"),
            ps: ps.expect("ps"),
            vs_full: vs_full.expect("vs"),
            ps_blur: ps_blur.expect("ps"),
            cbuf: cbuf.expect("cbuf"),
            sampler: sampler.expect("sampler"),
            blend: blend.expect("blend"),
            timers,
            next_timer: 0,
            gpu_ms: Vec::new(),
        })
    }

    /// Reads a timer set that was used before (waits for it: it is eight frames old).
    fn collect(&mut self, i: usize) {
        let [disjoint, start, end] = &self.timers[i];
        let mut d = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
        let (mut a, mut b) = (0u64, 0u64);
        // SAFETY: each out buffer matches its query's data type and size.
        unsafe {
            let c = &self.context;
            let got = c.GetData(
                disjoint,
                Some((&raw mut d).cast()),
                size_of_val(&d) as u32,
                0,
            );
            let _ = c.GetData(start, Some((&raw mut a).cast()), 8, 0);
            let _ = c.GetData(end, Some((&raw mut b).cast()), 8, 0);
            if got.is_ok() && !d.Disjoint.as_bool() && d.Frequency > 0 && b > a {
                self.gpu_ms
                    .push((b - a) as f64 * 1000.0 / d.Frequency as f64);
            }
        }
    }

    fn pass(&self, to: &ID3D11RenderTargetView, w: u32, h: u32) {
        let viewport = D3D11_VIEWPORT {
            Width: w as f32,
            Height: h as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        // SAFETY: binding our own state on our own context.
        unsafe {
            self.context.PSSetShaderResources(0, Some(&[None, None]));
            self.context
                .OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            self.context.RSSetViewports(Some(&[viewport]));
        }
    }

    fn set_shape(&self, shape: &Shape) {
        // SAFETY: `Shape` is the constant buffer's exact layout.
        unsafe {
            self.context.UpdateSubresource(
                &self.cbuf,
                0,
                None,
                std::ptr::from_ref(shape).cast(),
                0,
                0,
            );
        }
    }

    /// Puts chrome pixels (premultiplied RGBA, the whole window's buffer) into the texture: all of it, or one box.
    pub fn upload_chrome(&mut self, px: &[u8], dirty: Option<(u32, u32, u32, u32)>) {
        let (w, h) = self.size;
        assert_eq!(px.len(), (w * h * 4) as usize);
        let (x, y, bw, bh) = dirty.unwrap_or((0, 0, w, h));
        let (bw, bh) = (bw.min(w.saturating_sub(x)), bh.min(h.saturating_sub(y)));
        if bw == 0 || bh == 0 {
            return;
        }
        let region = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + bw,
            bottom: y + bh,
            back: 1,
        };
        let from = ((y * w + x) * 4) as usize;
        // SAFETY: the box is inside the texture and the source holds every row of it at a pitch of `w * 4`.
        unsafe {
            self.context.UpdateSubresource(
                &self.chrome,
                0,
                Some(&region),
                px[from..].as_ptr().cast(),
                w * 4,
                0,
            );
        }
        self.has_chrome = true;
    }

    /// The last page frame taken.
    pub fn page_texture(&self) -> &ID3D11Texture2D {
        &self.sharp.tex
    }

    /// Takes a new page frame: copy it and make the frost.
    pub fn set_page(&mut self, page: &ID3D11Texture2D) -> Result<()> {
        let (w, h) = self.size;
        let c = self.context.clone();
        // SAFETY: all resources are ours and live; sizes match the textures they were made for.
        unsafe {
            c.CopyResource(&self.sharp.tex, page);

            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetConstantBuffers(0, Some(&[Some(self.cbuf.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.cbuf.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.OMSetBlendState(None, None, u32::MAX);
            c.VSSetShader(&self.vs_full, None);
            c.PSSetShader(&self.ps_blur, None);
            // Half size (a zero step is a plain bilinear shrink), then across and down.
            let (hw, hh) = (w / 2, h / 2);
            for (from, to, step) in [
                (&self.sharp, &self.half, [0.0, 0.0]),
                (&self.half, &self.blur_a, [0.8 / hw as f32, 0.0]),
                (&self.blur_a, &self.blur_b, [0.0, 0.8 / hh as f32]),
            ] {
                self.set_shape(&Shape {
                    rect: [step[0], step[1], 0.0, 0.0],
                    ..Default::default()
                });
                self.pass(&to.rtv, hw, hh);
                c.PSSetShaderResources(0, Some(&[Some(from.srv.clone())]));
                c.Draw(3, 0);
            }
        }
        Ok(())
    }

    /// Draws the glass shapes and the chrome above them, and presents. The page is the last one taken.
    pub fn compose(&mut self, shapes: &[Shape]) -> Result<()> {
        let slot = self.next_timer % self.timers.len();
        if self.next_timer >= self.timers.len() {
            self.collect(slot);
        }
        self.next_timer += 1;
        let c = self.context.clone();
        // SAFETY: all resources are ours and live; sizes match the textures they were made for.
        unsafe {
            c.Begin(&self.timers[slot][0]);
            c.End(&self.timers[slot][1]);

            let back: ID3D11Texture2D = self.swapchain.GetBuffer(0)?;
            let mut rtv = None;
            self.device
                .CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            self.draw(&rtv.expect("back buffer view"), shapes);

            c.End(&self.timers[slot][2]);
            c.End(&self.timers[slot][0]);
            self.swapchain.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// The glass shapes and the chrome above them into `rtv` (the window's size).
    fn draw(&self, rtv: &ID3D11RenderTargetView, shapes: &[Shape]) {
        let (w, h) = self.size;
        let c = self.context.clone();
        // SAFETY: all resources are ours and live; sizes match the textures they were made for.
        unsafe {
            self.pass(rtv, w, h);
            c.ClearRenderTargetView(rtv, &[0.0; 4]);
            c.VSSetConstantBuffers(0, Some(&[Some(self.cbuf.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.cbuf.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.PSSetShaderResources(
                0,
                Some(&[Some(self.sharp.srv.clone()), Some(self.blur_b.srv.clone())]),
            );
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.OMSetBlendState(&self.blend, None, u32::MAX);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            for shape in shapes {
                let mut s = *shape;
                s.screen[0] = w as f32;
                s.screen[1] = h as f32;
                self.set_shape(&s);
                c.Draw(4, 0);
            }
            if self.has_chrome {
                c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                c.VSSetShader(&self.vs_full, None);
                c.PSSetShader(&self.ps_chrome, None);
                c.PSSetShaderResources(2, Some(&[Some(self.chrome_srv.clone())]));
                c.Draw(3, 0);
            }
            c.OMSetRenderTargets(None, None);
        }
    }

    /// What `compose` presents, drawn into a texture of our own and read back (premultiplied RGBA).
    pub fn overlay(&self, shapes: &[Shape]) -> Result<Vec<u8>> {
        let (w, h) = self.size;
        let to = target(&self.device, w, h)?;
        self.draw(&to.rtv, shapes);
        Ok(read_back(&self.device, &self.context, &to.tex)?.2)
    }

    /// One frame of the first proof: a new page frame, then the glass.
    pub fn render(&mut self, page: &ID3D11Texture2D, shapes: &[Shape]) -> Result<()> {
        self.set_page(page)?;
        self.compose(shapes)
    }

    /// Waits until the GPU has done everything asked of it so far.
    pub fn finish(&self) -> Result<()> {
        let mut query = None;
        // SAFETY: an event query of our own; `GetData` writes one BOOL.
        unsafe {
            self.device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut query),
            )?;
            let query = query.expect("query");
            self.context.End(&query);
            let mut done = 0i32;
            while done == 0 {
                self.context
                    .GetData(&query, Some((&raw mut done).cast()), 4, 0)?;
            }
        }
        Ok(())
    }
}

pub fn chrome_texture(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    dynamic: bool,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: if dynamic {
            D3D11_USAGE_DYNAMIC
        } else {
            D3D11_USAGE_DEFAULT
        },
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: if dynamic {
            D3D11_CPU_ACCESS_WRITE.0 as u32
        } else {
            0
        },
        MiscFlags: 0,
    };
    let mut tex = None;
    // SAFETY: a plain texture with no initial data.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
    Ok(tex.expect("texture"))
}

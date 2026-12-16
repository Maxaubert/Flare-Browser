//! D3D11: the picture of what is behind the window goes in, glass and chrome come out in a premultiplied
//! composition swapchain.

use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const HLSL: &str = include_str!("desk.hlsl");

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Constants {
    pub rect: [f32; 4],
    pub lens: [f32; 4],
    pub look: [f32; 4],
    pub hole: [f32; 4],
    pub more: [f32; 4],
}

struct Target {
    tex: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    rtv: ID3D11RenderTargetView,
    size: (u32, u32),
}

/// Everything that has the window's size.
struct WindowSized {
    size: (u32, u32),
    /// The picture behind the window as last drawn, and the newest one (compared before anything is redrawn).
    back: Target,
    fresh: Target,
    half: Target,
    b1: [Target; 2],
    quarter: Target,
    b2: [Target; 2],
    eighth: Target,
    b3: [Target; 2],
    chrome: ID3D11Texture2D,
    chrome_srv: ID3D11ShaderResourceView,
}

pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub swapchain: IDXGISwapChain1,
    pub adapter: String,
    sized: WindowSized,
    vs: ID3D11VertexShader,
    ps_glass: ID3D11PixelShader,
    ps_chrome: ID3D11PixelShader,
    ps_blur: ID3D11PixelShader,
    ps_diff: ID3D11PixelShader,
    cbuf: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    scissor: ID3D11RasterizerState,
    changed: ID3D11Query,
    timers: Vec<[ID3D11Query; 3]>,
    next_timer: usize,
    /// GPU time of each finished redraw, in ms (read back eight redraws late).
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
            s!("desk.hlsl"),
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

/// A 2D texture, with its first pixels if given (four bytes each, row after row).
pub fn texture(
    device: &ID3D11Device,
    (w, h): (u32, u32),
    format: DXGI_FORMAT,
    usage: D3D11_USAGE,
    bind: u32,
    cpu: u32,
    pixels: Option<&[u8]>,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    };
    let data = pixels.map(|p| {
        assert_eq!(p.len(), (w * h * 4) as usize);
        D3D11_SUBRESOURCE_DATA {
            pSysMem: p.as_ptr().cast(),
            SysMemPitch: w * 4,
            SysMemSlicePitch: 0,
        }
    });
    let mut tex = None;
    // SAFETY: the initial data, if any, holds every row at the pitch given.
    unsafe {
        device.CreateTexture2D(&desc, data.as_ref().map(std::ptr::from_ref), Some(&mut tex))?
    };
    Ok(tex.expect("texture"))
}

fn target(device: &ID3D11Device, size: (u32, u32)) -> Result<Target> {
    let size = (size.0.max(1), size.1.max(1));
    let bind = (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32;
    let tex = texture(
        device,
        size,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        D3D11_USAGE_DEFAULT,
        bind,
        0,
        None,
    )?;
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
        size,
    })
}

fn window_sized(device: &ID3D11Device, (w, h): (u32, u32)) -> Result<WindowSized> {
    let t = |d: u32| target(device, (w / d, h / d));
    let chrome = texture(
        device,
        (w, h),
        DXGI_FORMAT_R8G8B8A8_UNORM,
        D3D11_USAGE_DEFAULT,
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
        0,
        Some(&vec![0; (w * h * 4) as usize]),
    )?;
    let mut chrome_srv = None;
    // SAFETY: a view of the texture just made.
    unsafe { device.CreateShaderResourceView(&chrome, None, Some(&mut chrome_srv))? };
    Ok(WindowSized {
        size: (w, h),
        back: t(1)?,
        fresh: t(1)?,
        half: t(2)?,
        b1: [t(2)?, t(2)?],
        quarter: t(4)?,
        b2: [t(4)?, t(4)?],
        eighth: t(8)?,
        b3: [t(8)?, t(8)?],
        chrome,
        chrome_srv: chrome_srv.expect("srv"),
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
        (w, h),
        desc.Format,
        D3D11_USAGE_STAGING,
        0,
        D3D11_CPU_ACCESS_READ.0 as u32,
        None,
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

        let vs_code = compile(s!("vsFull"), s!("vs_5_0"))?;
        let (mut vs, mut ps_glass, mut ps_chrome, mut ps_blur, mut ps_diff) =
            (None, None, None, None, None);
        let (mut cbuf, mut sampler, mut blend, mut scissor) = (None, None, None, None);
        // SAFETY: byte code from the compiler, complete descriptions.
        unsafe {
            device.CreateVertexShader(&vs_code, None, Some(&mut vs))?;
            for (entry, out) in [
                (s!("psGlass"), &mut ps_glass),
                (s!("psChrome"), &mut ps_chrome),
                (s!("psBlur"), &mut ps_blur),
                (s!("psDiff"), &mut ps_diff),
            ] {
                device.CreatePixelShader(&compile(entry, s!("ps_5_0"))?, None, Some(out))?;
            }
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Constants>() as u32,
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
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    ScissorEnable: true.into(),
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut scissor),
            )?;
        }
        let query = |kind| -> Result<ID3D11Query> {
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
        let changed = query(D3D11_QUERY_OCCLUSION)?;
        let mut timers = Vec::new();
        for _ in 0..8 {
            timers.push([
                query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
                query(D3D11_QUERY_TIMESTAMP)?,
                query(D3D11_QUERY_TIMESTAMP)?,
            ]);
        }
        Ok(Gpu {
            sized: window_sized(&device, (w, h))?,
            vs: vs.expect("vs"),
            ps_glass: ps_glass.expect("ps"),
            ps_chrome: ps_chrome.expect("ps"),
            ps_blur: ps_blur.expect("ps"),
            ps_diff: ps_diff.expect("ps"),
            cbuf: cbuf.expect("cbuf"),
            sampler: sampler.expect("sampler"),
            blend: blend.expect("blend"),
            scissor: scissor.expect("rasterizer"),
            changed,
            timers,
            next_timer: 0,
            gpu_ms: Vec::new(),
            device,
            context,
            swapchain,
            adapter,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.sized.size
    }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        if (w, h) == self.sized.size {
            return Ok(());
        }
        // SAFETY: nothing of ours holds a back buffer between frames.
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            self.swapchain
                .ResizeBuffers(2, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.sized = window_sized(&self.device, (w, h))?;
        Ok(())
    }

    /// Takes the box of `desk` under a window at `(x, y)` (in the desk picture's pixels) as the newest picture.
    pub fn take_backdrop(&self, desk: &ID3D11Texture2D, x: i32, y: i32) {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a live texture.
        unsafe { desk.GetDesc(&mut d) };
        let (w, h) = self.sized.size;
        let (left, top) = (x.max(0), y.max(0));
        let right = (x + w as i32).min(d.Width as i32);
        let bottom = (y + h as i32).min(d.Height as i32);
        // SAFETY: the box is clipped to both textures.
        unsafe {
            self.context
                .ClearRenderTargetView(&self.sized.fresh.rtv, &[0.5, 0.5, 0.5, 1.0]);
            if right > left && bottom > top {
                let from = D3D11_BOX {
                    left: left as u32,
                    top: top as u32,
                    front: 0,
                    right: right as u32,
                    bottom: bottom as u32,
                    back: 1,
                };
                self.context.CopySubresourceRegion(
                    &self.sized.fresh.tex,
                    0,
                    (left - x) as u32,
                    (top - y) as u32,
                    0,
                    desk,
                    0,
                    Some(&from),
                );
            }
        }
    }

    fn pass(&self, to: Option<&ID3D11RenderTargetView>, (w, h): (u32, u32)) {
        let viewport = D3D11_VIEWPORT {
            Width: w as f32,
            Height: h as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        // SAFETY: binding our own state on our own context.
        unsafe {
            let c = &self.context;
            c.PSSetShaderResources(0, Some(&[None, None, None, None, None]));
            c.OMSetRenderTargets(Some(&[to.cloned()]), None);
            c.RSSetState(None);
            c.RSSetViewports(Some(&[viewport]));
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.cbuf.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.OMSetBlendState(None, None, u32::MAX);
        }
    }

    fn set(&self, k: &Constants) {
        // SAFETY: `Constants` is the constant buffer's exact layout.
        unsafe {
            self.context
                .UpdateSubresource(&self.cbuf, 0, None, std::ptr::from_ref(k).cast(), 0, 0);
        }
    }

    /// Whether the newest picture differs from the one the glass shows. This is what keeps an unchanged desktop
    /// cheap, and what would end a feedback loop: our own redraw does not change what is behind us.
    pub fn backdrop_changed(&self) -> Result<bool> {
        let s = &self.sized;
        // No render target at all: only the number of samples that pass matters.
        self.pass(None, s.size);
        // SAFETY: our own context and query.
        unsafe {
            let c = &self.context;
            c.PSSetShader(&self.ps_diff, None);
            c.PSSetShaderResources(
                0,
                Some(&[Some(s.fresh.srv.clone()), Some(s.back.srv.clone())]),
            );
            c.Begin(&self.changed);
            c.Draw(3, 0);
            c.End(&self.changed);
            // `GetData` answers success with the value untouched while the GPU is not done.
            let mut samples = u64::MAX;
            // Bounded: a stalled GPU must not spin the UI thread for good. Past the limit we just redraw.
            let asked = std::time::Instant::now();
            while samples == u64::MAX && asked.elapsed() < std::time::Duration::from_millis(100) {
                c.GetData(&self.changed, Some((&raw mut samples).cast()), 8, 0)?;
                std::thread::yield_now();
            }
            Ok(samples > 0)
        }
    }

    /// Makes the newest picture the shown one and builds its blurred copies.
    fn prepare(&mut self) {
        std::mem::swap(&mut self.sized.back, &mut self.sized.fresh);
        let s = &self.sized;
        let c = self.context.clone();
        // Each level: shrink to half, then a Gaussian across and down.
        for (from, small, blur) in [
            (&s.back, &s.half, &s.b1),
            (&s.b1[1], &s.quarter, &s.b2),
            (&s.b2[1], &s.eighth, &s.b3),
        ] {
            let (w, h) = small.size;
            for (from, to, step) in [
                (from, small, [0.0, 0.0]),
                (small, &blur[0], [1.2 / w as f32, 0.0]),
                (&blur[0], &blur[1], [0.0, 1.2 / h as f32]),
            ] {
                self.set(&Constants {
                    rect: [step[0], step[1], 0.0, 0.0],
                    ..Default::default()
                });
                self.pass(Some(&to.rtv), to.size);
                // SAFETY: our own resources; the source is never the target.
                unsafe {
                    c.PSSetShader(&self.ps_blur, None);
                    c.PSSetShaderResources(0, Some(&[Some(from.srv.clone())]));
                    c.Draw(3, 0);
                }
            }
        }
    }

    /// Puts chrome pixels (premultiplied RGBA, the whole window's buffer) into the texture.
    pub fn upload_chrome(&mut self, px: &[u8], dirty: Option<(u32, u32, u32, u32)>) {
        let (w, h) = self.sized.size;
        if px.len() != (w * h * 4) as usize {
            return;
        }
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
                &self.sized.chrome,
                0,
                Some(&region),
                px[from..].as_ptr().cast(),
                w * 4,
                0,
            );
        }
    }

    /// The shapes (the first is the slab) and the chrome above them into `rtv`.
    fn draw(&self, rtv: &ID3D11RenderTargetView, shapes: &[Constants]) {
        let s = &self.sized;
        let c = self.context.clone();
        self.pass(Some(rtv), s.size);
        // SAFETY: all resources are ours and live.
        unsafe {
            c.ClearRenderTargetView(rtv, &[0.0; 4]);
            c.OMSetBlendState(&self.blend, None, u32::MAX);
            c.PSSetShaderResources(
                0,
                Some(&[
                    Some(s.back.srv.clone()),
                    Some(s.b1[1].srv.clone()),
                    Some(s.b2[1].srv.clone()),
                    Some(s.b3[1].srv.clone()),
                    Some(s.chrome_srv.clone()),
                ]),
            );
            c.PSSetShader(&self.ps_glass, None);
            c.RSSetState(&self.scissor);
            // Each shape only shades its own box, with room for its shadow.
            for k in shapes {
                let pad = 40.0 * k.more[2];
                c.RSSetScissorRects(Some(&[RECT {
                    left: (k.rect[0] - pad).max(0.0) as i32,
                    top: (k.rect[1] - pad).max(0.0) as i32,
                    right: (k.rect[0] + k.rect[2] + pad) as i32,
                    bottom: (k.rect[1] + k.rect[3] + pad) as i32,
                }]));
                self.set(k);
                c.Draw(3, 0);
            }
            c.RSSetState(None);
            if let Some(first) = shapes.first() {
                self.set(first);
            }
            c.PSSetShader(&self.ps_chrome, None);
            c.Draw(3, 0);
            c.OMSetRenderTargets(None, None);
        }
    }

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

    /// One redraw: the blurs if the picture is new, the glass, the chrome, present.
    pub fn redraw(&mut self, new_picture: bool, shapes: &[Constants]) -> Result<()> {
        let slot = self.next_timer % self.timers.len();
        if self.next_timer >= self.timers.len() {
            self.collect(slot);
        }
        self.next_timer += 1;
        // SAFETY: our own context, queries and swapchain.
        unsafe {
            self.context.Begin(&self.timers[slot][0]);
            self.context.End(&self.timers[slot][1]);
            if new_picture {
                self.prepare();
            }
            let back: ID3D11Texture2D = self.swapchain.GetBuffer(0)?;
            let mut rtv = None;
            self.device
                .CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            self.draw(&rtv.expect("back buffer view"), shapes);
            self.context.End(&self.timers[slot][2]);
            self.context.End(&self.timers[slot][0]);
            self.swapchain.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// What `redraw` presents, and the picture it lies over (for the saved proof pictures).
    pub fn overlay_and_backdrop(&self, shapes: &[Constants]) -> Result<(Vec<u8>, Vec<u8>)> {
        let to = target(&self.device, self.sized.size)?;
        self.draw(&to.rtv, shapes);
        Ok((
            read_back(&self.device, &self.context, &to.tex)?.2,
            read_back(&self.device, &self.context, &self.sized.back.tex)?.2,
        ))
    }
}

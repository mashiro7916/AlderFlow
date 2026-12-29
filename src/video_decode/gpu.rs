//! Direct3D 11 sampling for Media Foundation. Only the reduced 32x32 RGB
//! fingerprint crosses back to the CPU. Non-DXGI sources use the software path.
use super::{Format, mf};
use std::{
    cell::{Cell, RefCell},
    ptr,
    sync::OnceLock,
};
use windows::{
    Win32::{
        Foundation::{HMODULE, LUID},
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
                D3D_SRV_DIMENSION_TEXTURE2D, Fxc::D3DCompile, ID3DInclude,
            },
            Direct3D11::*,
            Dxgi::{
                Common::*, CreateDXGIFactory1, DXGI_ADAPTER_FLAG_REMOTE,
                DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter,
                IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
            },
        },
        Media::MediaFoundation::*,
    },
    core::{Interface, PCSTR, s},
};

// Match the CPU's stratified box filter, aperture, orientation and YUV matrix.
// In particular, do not stretch padded pixels from decoder-owned surfaces.
const SHADER: &str = r#"
cbuffer LayoutInfo : register(b0) {
    uint2 origin;
    uint2 size;
    uint angle;
    uint fullRange;
    uint2 padding;
    int4 factors;
};
Texture2D<float> luma : register(t0);
Texture2D<float2> chroma : register(t1);
RWTexture2D<uint> result : register(u0);

[numthreads(8, 8, 1)]
void reduceFrame(uint3 id : SV_DispatchThreadID) {
    uint2 dims = (angle == 90 || angle == 270) ? size.yx : size;
    uint2 taps = clamp(dims / 32u, uint2(1, 1), uint2(6, 6));
    uint3 total = 0;
    [loop] for (uint j = 0; j < taps.y; j++) {
        [loop] for (uint i = 0; i < taps.x; i++) {
            uint2 q = ((id.xy * taps + uint2(i,j)) * 2u + 1u) * dims / (64u * taps);
            uint2 p = q;
            if (angle == 90) p = uint2(q.y, size.y - 1u - q.x);
            if (angle == 180) p = size - 1u - q;
            if (angle == 270) p = uint2(size.x - 1u - q.y, q.x);
            p += origin;
            int y = (int)round(luma.Load(int3(p,0)) * 255.0);
            int2 uv = (int2)round(chroma.Load(int3(p / 2u,0)) * 255.0) - 128;
            int yy = fullRange != 0 ? y * 256 : (y - 16) * 298;
            int3 color = int3(yy + factors.x * uv.y,
                yy - factors.y * uv.x - factors.z * uv.y, yy + factors.w * uv.x);
            total += (uint3)clamp((color + 128) >> 8, 0, 255);
        }
    }
    uint count = taps.x * taps.y;
    uint3 rgb = (total + count / 2u) / count;
    result[id.xy] = rgb.x | (rgb.y << 8) | (rgb.z << 16);
}
"#;

fn bytecode() -> Result<&'static [u8], String> {
    static CODE: OnceLock<Result<Vec<u8>, String>> = OnceLock::new();
    CODE.get_or_init(|| unsafe {
        let mut code = None;
        mf(
            D3DCompile(
                SHADER.as_ptr().cast(),
                SHADER.len(),
                PCSTR::null(),
                None,
                None::<&ID3DInclude>,
                s!("reduceFrame"),
                s!("cs_5_0"),
                0,
                0,
                &mut code,
                None,
            ),
            "編譯 GPU 取樣程式",
        )?;
        let blob = code.ok_or("GPU 取樣程式無效")?;
        Ok(
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
                .to_vec(),
        )
    })
    .as_ref()
    .map(Vec::as_slice)
    .map_err(Clone::clone)
}

// D3D objects may outlive MFStartup; device managers and reader objects may not.
// A worker reuses its own context, never one claimed by a different worker.
#[derive(Clone)]
struct Device {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    lock: ID3D11Multithread,
    shader: ID3D11ComputeShader,
}

fn create_device(
    adapter: Option<&IDXGIAdapter>,
) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let (mut dev, mut ctx) = (None, None);
    let driver = if adapter.is_some() {
        D3D_DRIVER_TYPE_UNKNOWN
    } else {
        D3D_DRIVER_TYPE_HARDWARE
    };
    mf(
        unsafe {
            D3D11CreateDevice(
                adapter,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
        },
        "建立硬體影片裝置",
    )?;
    Ok((
        dev.ok_or("未取得 D3D11 裝置")?,
        ctx.ok_or("未取得 D3D11 執行環境")?,
    ))
}

// Cache identifiers only. Each worker still creates and owns its own D3D context.
#[derive(Default)]
struct Adapters {
    default: Option<LUID>,
    primary: Option<LUID>,
    secondary: Option<LUID>,
}

fn factory() -> windows::core::Result<IDXGIFactory6> {
    unsafe { CreateDXGIFactory1::<IDXGIFactory1>()?.cast() }
}

fn adapters() -> &'static Adapters {
    static PLAN: OnceLock<Adapters> = OnceLock::new();
    PLAN.get_or_init(|| unsafe {
        let mut plan = Adapters::default();
        let Ok(dxgi) = factory() else {
            return plan;
        };
        plan.default = dxgi
            .EnumAdapters1(0)
            .and_then(|a| a.GetDesc1())
            .ok()
            .map(|d| d.AdapterLuid);
        for i in 0..32 {
            let Ok(adapter) = dxgi.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                i,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            ) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 | DXGI_ADAPTER_FLAG_REMOTE.0) as u32 != 0
                || plan.primary == Some(desc.AdapterLuid)
            {
                continue;
            }
            // A display output alone is not evidence of hardware video decoding.
            let Ok(adapter) = adapter.cast::<IDXGIAdapter>() else {
                continue;
            };
            let Ok((dev, _ctx)) = create_device(Some(&adapter)) else {
                continue;
            };
            let Ok(video) = dev.cast::<ID3D11VideoDevice>() else {
                continue;
            };
            if !(0..video.GetVideoDecoderProfileCount()).any(|n| {
                video
                    .GetVideoDecoderProfile(n)
                    .and_then(|p| video.CheckVideoDecoderFormat(&p, DXGI_FORMAT_NV12))
                    .is_ok_and(|supported| supported.as_bool())
            }) {
                continue;
            }
            if plan.primary.is_none() {
                plan.primary = Some(desc.AdapterLuid);
            } else {
                plan.secondary = Some(desc.AdapterLuid);
                break;
            }
        }
        plan
    })
}

thread_local! {
    static ALTERNATIVE: Cell<bool> = const { Cell::new(false) };
}

impl Device {
    fn obtain(id: Option<LUID>) -> Result<Self, String> {
        thread_local! {
            static ACTIVE: RefCell<Vec<(Option<LUID>, Device)>> = const { RefCell::new(Vec::new()) };
        }
        ACTIVE.with(|slot| unsafe {
            let mut devices = slot.borrow_mut();
            if let Some(i) = devices.iter().position(|(key, _)| *key == id) {
                if devices[i].1.dev.GetDeviceRemovedReason().is_ok() {
                    return Ok(devices[i].1.clone());
                }
                devices.swap_remove(i);
            }
            let adapter = id
                .map(|luid| {
                    mf(
                        factory().and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter>(luid)),
                        "選取影片解碼裝置",
                    )
                })
                .transpose()?;
            let (dev, ctx) = create_device(adapter.as_ref())?;
            #[cfg(test)]
            if let Ok(desc) = dev
                .cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>()
                .and_then(|v| v.GetAdapter())
                .and_then(|a| a.GetDesc())
            {
                let n = desc
                    .Description
                    .iter()
                    .position(|&v| v == 0)
                    .unwrap_or(desc.Description.len());
                eprintln!(
                    "AlderFlow D3D11 adapter: {}",
                    String::from_utf16_lossy(&desc.Description[..n])
                );
            }
            let lock: ID3D11Multithread = mf(ctx.cast(), "取得影片裝置執行緒保護")?;
            let _ = lock.SetMultithreadProtected(true);
            let mut shader = None;
            mf(
                dev.CreateComputeShader(
                    bytecode()?,
                    None::<&ID3D11ClassLinkage>,
                    Some(&mut shader),
                ),
                "建立 GPU 取樣程式",
            )?;
            let shader = shader.ok_or("未取得 GPU 取樣程式")?;
            let active = Device {
                dev,
                ctx,
                lock,
                shader,
            };
            devices.push((id, active.clone()));
            Ok(active)
        })
    }

    fn texture(
        &self,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        bind: u32,
    ) -> Result<ID3D11Texture2D, String> {
        let mut texture = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if bind == 0 {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: bind,
            CPUAccessFlags: if bind == 0 {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        mf(
            unsafe { self.dev.CreateTexture2D(&desc, None, Some(&mut texture)) },
            "配置影片 GPU 貼圖",
        )?;
        texture.ok_or_else(|| "未取得 GPU 貼圖".into())
    }
}

struct Planes {
    size: (u32, u32),
    input: ID3D11Texture2D,
    views: [Option<ID3D11ShaderResourceView>; 2],
}

impl Planes {
    fn new(device: &Device, size: (u32, u32)) -> Result<Self, String> {
        // Decoder textures are often arrays with no SHADER_RESOURCE bind flag.
        // Copy just this NV12 slice locally, never map the full frame on the CPU.
        let input = device.texture(
            size.0,
            size.1,
            DXGI_FORMAT_NV12,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
        )?;
        let mut views = [None, None];
        for (i, format) in [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM]
            .into_iter()
            .enumerate()
        {
            let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            };
            mf(
                unsafe {
                    device
                        .dev
                        .CreateShaderResourceView(&input, Some(&desc), Some(&mut views[i]))
                },
                "配置 NV12 取樣平面",
            )?;
            if views[i].is_none() {
                return Err("無法取得 NV12 取樣平面".into());
            }
        }
        Ok(Self { size, input, views })
    }
}

struct Guard<'a>(&'a ID3D11Multithread);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        unsafe {
            self.0.Leave();
        }
    }
}

pub(super) struct Gpu {
    device: Device,
    _manager: IMFDXGIDeviceManager,
    planes: Option<Planes>,
    constants: ID3D11Buffer,
    output: ID3D11Texture2D,
    view: ID3D11UnorderedAccessView,
    staging: ID3D11Texture2D,
}

impl Gpu {
    pub(super) fn attach(attrs: &IMFAttributes) -> Result<Self, String> {
        let id = adapters().primary;
        match Device::obtain(id) {
            Ok(device) => Self::attach_device(attrs, device, id),
            Err(_) if id.is_some() => Self::attach_default(attrs),
            Err(e) => {
                ALTERNATIVE.set(false);
                Err(e)
            }
        }
    }

    pub(super) fn has_secondary() -> bool {
        adapters().secondary.is_some()
    }

    pub(super) fn prefers_alternative() -> bool {
        ALTERNATIVE.get()
    }

    pub(super) fn attach_secondary(attrs: &IMFAttributes) -> Result<Self, String> {
        ALTERNATIVE.set(false);
        let id = adapters().secondary.ok_or("沒有第二張可用的硬體解碼裝置")?;
        Self::attach_device(attrs, Device::obtain(Some(id))?, Some(id))
    }

    pub(super) fn attach_default(attrs: &IMFAttributes) -> Result<Self, String> {
        ALTERNATIVE.set(false);
        Self::attach_device(attrs, Device::obtain(None)?, None)
    }

    fn attach_device(
        attrs: &IMFAttributes,
        device: Device,
        id: Option<LUID>,
    ) -> Result<Self, String> {
        ALTERNATIVE.set(id.is_some() && id != adapters().default);
        unsafe {
            let (mut token, mut manager) = (0, None);
            mf(
                MFCreateDXGIDeviceManager(&mut token, &mut manager),
                "建立 DXGI 裝置管理員",
            )?;
            let manager = manager.ok_or("未取得 DXGI 裝置管理員")?;
            mf(manager.ResetDevice(&device.dev, token), "指定硬體解碼裝置")?;
            mf(
                attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager),
                "設定影片硬體加速",
            )?;
            mf(
                attrs.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 0),
                "啟用 DXVA",
            )?;
            mf(
                attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1),
                "啟用硬體轉換",
            )?;
            let mut cb = None;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: 48,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            mf(
                device.dev.CreateBuffer(&desc, None, Some(&mut cb)),
                "建立 GPU 影片參數",
            )?;
            let constants = cb.ok_or("未取得影片參數緩衝區")?;
            let output = device.texture(
                32,
                32,
                DXGI_FORMAT_R32_UINT,
                D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            )?;
            let staging = device.texture(32, 32, DXGI_FORMAT_R32_UINT, 0)?;
            let mut view = None;
            mf(
                device
                    .dev
                    .CreateUnorderedAccessView(&output, None, Some(&mut view)),
                "指定 GPU 輸出",
            )?;
            let view = view.ok_or("未取得 GPU 輸出")?;
            Ok(Self {
                device,
                _manager: manager,
                planes: None,
                constants,
                output,
                view,
                staging,
            })
        }
    }

    pub(super) fn render(&mut self, sample: &IMFSample, f: Format) -> Result<Vec<u8>, String> {
        if !f.nv12 {
            return Err("GPU 取樣需要 NV12 畫面".into());
        }
        let device = &self.device;
        unsafe {
            let buffer = mf(sample.GetBufferByIndex(0), "取得影片表面")?;
            let dxgi: IMFDXGIBuffer = mf(buffer.cast(), "取得 DXGI 硬體畫面")?;
            let sub = mf(dxgi.GetSubresourceIndex(), "取得畫面索引")?;
            let mut raw = ptr::null_mut();
            mf(
                dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw),
                "取得解碼貼圖",
            )?;
            if raw.is_null() {
                return Err("解碼貼圖無效".into());
            }
            let source = ID3D11Texture2D::from_raw(raw);
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut desc);
            if desc.Format != DXGI_FORMAT_NV12
                || desc.MipLevels != 1
                || sub >= desc.ArraySize
                || desc.Width < f.width as u32
                || desc.Height < f.height as u32
                || desc.Width > 16384
                || desc.Height > 16384
                || desc.SampleDesc.Count != 1
                || mf(source.GetDevice(), "讀取解碼裝置")? != device.dev
            {
                return Err("影片硬體表面與取樣裝置不相容".into());
            }
            let size = (desc.Width, desc.Height);
            if self.planes.as_ref().is_none_or(|p| p.size != size) {
                self.planes = Some(Planes::new(device, size)?);
            }
            let planes = self.planes.as_ref().ok_or("無法取得取樣平面")?;
            let (rv, gu, gv, bu) = f.coefficients();
            let settings = [
                f.left as u32,
                f.top as u32,
                f.visible_w as u32,
                f.visible_h as u32,
                f.rotation,
                u32::from(f.full_range),
                0,
                0,
                rv as u32,
                gu as u32,
                gv as u32,
                bu as u32,
            ];
            let ctx = &device.ctx;
            device.lock.Enter();
            let _guard = Guard(&device.lock);
            ctx.CopySubresourceRegion(&planes.input, 0, 0, 0, 0, &source, sub, None);
            ctx.UpdateSubresource(&self.constants, 0, None, settings.as_ptr().cast(), 0, 0);
            ctx.CSSetShader(&device.shader, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            ctx.CSSetShaderResources(0, Some(&planes.views));
            ctx.CSSetUnorderedAccessViews(0, 1, Some([Some(self.view.clone())].as_ptr()), None);
            ctx.Dispatch(4, 4, 1);
            ctx.CSSetUnorderedAccessViews(0, 1, Some([None].as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&[None, None]));
            ctx.CSSetConstantBuffers(0, Some(&[None]));
            ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
            ctx.CopyResource(&self.staging, &self.output);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            let mut rgb = Vec::with_capacity(32 * 32 * 3);
            mf(
                ctx.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)),
                "讀回 GPU 取樣",
            )?;
            if mapped.pData.is_null() || mapped.RowPitch < 128 {
                ctx.Unmap(&self.staging, 0);
                return Err("GPU 取樣緩衝區無效".into());
            }
            for y in 0..32 {
                let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                for pixel in std::slice::from_raw_parts(row, 128).chunks_exact(4) {
                    rgb.extend_from_slice(&pixel[..3]);
                }
            }
            ctx.Unmap(&self.staging, 0);
            Ok(rgb)
        }
    }
}

use crate::sys::to_wide_null;
use std::collections::HashMap;
use vdesk_core::{
    BarLayout, BarStyle, NUMBER_FONT_SIZE, NUMBER_OCCUPIED_DOT_DIAMETER, Palette, RgbaColor,
};
use windows::core::{Interface, PCWSTR, w};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_POINT_2F, D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device,
    ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGIDevice, IDXGIDevice3, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};

const D2DERR_RECREATE_TARGET: i32 = 0x8899000Cu32 as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderOutcome {
    Ok,
    DeviceLost,
}

pub struct GraphicsDevice {
    d3d_device: ID3D11Device,
    dxgi_device3: Option<IDXGIDevice3>,
    dxgi_factory: IDXGIFactory2,
    d2d_device: ID2D1Device,
    dcomp_device: IDCompositionDevice,
    dwrite_factory: IDWriteFactory,
    format_cache: HashMap<(String, bool), IDWriteTextFormat>,
}

impl GraphicsDevice {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let feature_levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];

            let mut d3d_device: Option<ID3D11Device> = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            // Use WARP first to avoid loading large GPU vendor driver DLLs and game overlay hooks
            // into this tiny taskbar indicator; DirectComposition still composites on the GPU.
            let warp = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                None,
                flags,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                None,
            );
            if warp.is_err() {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    None,
                    flags,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    None,
                )
                .map_err(|e| format!("D3D11CreateDevice(HARDWARE) failed: {e}"))?;
            }
            let d3d_device = d3d_device.ok_or_else(|| "D3D11CreateDevice returned None".to_owned())?;

            let dxgi_device: IDXGIDevice = d3d_device
                .cast()
                .map_err(|e| format!("cast IDXGIDevice failed: {e}"))?;
            let dxgi_device3: Option<IDXGIDevice3> = d3d_device.cast().ok();
            let adapter = dxgi_device
                .GetAdapter()
                .map_err(|e| format!("GetAdapter failed: {e}"))?;
            let dxgi_factory: IDXGIFactory2 = adapter
                .GetParent()
                .map_err(|e| format!("GetParent(IDXGIFactory2) failed: {e}"))?;

            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let d2d_device = d2d_factory
                .CreateDevice(&dxgi_device)
                .map_err(|e| format!("ID2D1Factory1::CreateDevice failed: {e}"))?;

            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
                .map_err(|e| format!("DCompositionCreateDevice failed: {e}"))?;

            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            Ok(Self {
                d3d_device,
                dxgi_device3,
                dxgi_factory,
                d2d_device,
                dcomp_device,
                dwrite_factory,
                format_cache: HashMap::new(),
            })
        }
    }

    pub fn trim(&self) {
        if let Some(dev3) = &self.dxgi_device3 {
            unsafe {
                dev3.Trim();
            }
        }
    }

    pub fn create_surface(
        &self,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: u32,
    ) -> Result<HostSurface, String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width_px,
                Height: height_px,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };

            let swap_chain: IDXGISwapChain1 = self
                .dxgi_factory
                .CreateSwapChainForComposition(&self.d3d_device, &desc, None)
                .map_err(|e| format!("CreateSwapChainForComposition failed: {e}"))?;

            let dcomp_target = self
                .dcomp_device
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("CreateTargetForHwnd failed: {e}"))?;
            let dcomp_visual = self
                .dcomp_device
                .CreateVisual()
                .map_err(|e| format!("CreateVisual failed: {e}"))?;
            dcomp_visual
                .SetContent(&swap_chain)
                .map_err(|e| format!("SetContent failed: {e}"))?;
            dcomp_target
                .SetRoot(&dcomp_visual)
                .map_err(|e| format!("SetRoot failed: {e}"))?;
            self.dcomp_device
                .Commit()
                .map_err(|e| format!("DirectComposition Commit failed: {e}"))?;

            let d2d_context = self
                .d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("CreateDeviceContext failed: {e}"))?;

            let mut surface = HostSurface {
                swap_chain,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                d2d_context,
                target_bitmap: None,
                width_px,
                height_px,
                dpi: dpi.max(96),
            };
            surface.bind_backbuffer()?;
            Ok(surface)
        }
    }

    pub fn text_format(&mut self, font_family: &str, bold: bool) -> Result<IDWriteTextFormat, String> {
        let key = (font_family.to_owned(), bold);
        if let Some(fmt) = self.format_cache.get(&key) {
            return Ok(fmt.clone());
        }
        let wide_family = to_wide_null(font_family);
        let weight = if bold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_REGULAR
        };
        let fmt = unsafe {
            let fmt = self
                .dwrite_factory
                .CreateTextFormat(
                    PCWSTR(wide_family.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    NUMBER_FONT_SIZE,
                    w!("en-us"),
                )
                .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            fmt
        };
        self.format_cache.insert(key, fmt.clone());
        Ok(fmt)
    }

    pub fn measure_text_dip(&mut self, text: &str, font_family: &str, bold: bool) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let Ok(fmt) = self.text_format(font_family, bold) else {
            return vdesk_core::layout::estimate_text_width_dip(text);
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            match self.dwrite_factory.CreateTextLayout(&wide, &fmt, 4096.0, 128.0) {
                Ok(layout) => {
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    if layout.GetMetrics(&mut metrics).is_ok() {
                        metrics.widthIncludingTrailingWhitespace.ceil()
                    } else {
                        vdesk_core::layout::estimate_text_width_dip(text)
                    }
                }
                Err(_) => vdesk_core::layout::estimate_text_width_dip(text),
            }
        }
    }
}

pub struct HostSurface {
    swap_chain: IDXGISwapChain1,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    d2d_context: ID2D1DeviceContext,
    target_bitmap: Option<ID2D1Bitmap1>,
    width_px: u32,
    height_px: u32,
    dpi: u32,
}

impl HostSurface {
    fn bind_backbuffer(&mut self) -> Result<(), String> {
        unsafe {
            let dxgi_surface: IDXGISurface = self
                .swap_chain
                .GetBuffer(0)
                .map_err(|e| format!("GetBuffer(0) failed: {e}"))?;

            let bitmap_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: self.dpi as f32,
                dpiY: self.dpi as f32,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };

            let bitmap = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bitmap_props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface failed: {e}"))?;

            self.d2d_context.SetTarget(&bitmap);
            self.d2d_context.SetDpi(self.dpi as f32, self.dpi as f32);
            self.d2d_context
                .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            self.d2d_context
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.target_bitmap = Some(bitmap);
        }
        Ok(())
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32, dpi: u32) -> Result<RenderOutcome, String> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        let dpi = dpi.max(96);
        if self.width_px == width_px && self.height_px == height_px && self.dpi == dpi {
            return Ok(RenderOutcome::Ok);
        }

        self.width_px = width_px;
        self.height_px = height_px;
        self.dpi = dpi;

        unsafe {
            self.d2d_context.SetTarget(None);
            self.target_bitmap = None;
            let res = self.swap_chain.ResizeBuffers(
                2,
                width_px,
                height_px,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG(0),
            );
            if let Err(err) = res {
                if is_device_lost(err.code().0) {
                    return Ok(RenderOutcome::DeviceLost);
                }
                return Err(format!("ResizeBuffers failed: {err}"));
            }
        }
        self.bind_backbuffer()?;
        Ok(RenderOutcome::Ok)
    }

    pub fn render(
        &mut self,
        gfx: &mut GraphicsDevice,
        layout: &BarLayout,
        style: BarStyle,
        palette: Palette,
        hovered_index: Option<usize>,
        font_family: &str,
    ) -> Result<RenderOutcome, String> {
        if self.target_bitmap.is_none() {
            self.bind_backbuffer()?;
        }

        let fmt_active = match style {
            BarStyle::Dots => None,
            BarStyle::Numbers | BarStyle::Names => Some(gfx.text_format(font_family, true)?),
        };
        let fmt_inactive = match style {
            BarStyle::Dots => None,
            BarStyle::Numbers | BarStyle::Names => Some(gfx.text_format(font_family, false)?),
        };

        unsafe {
            let ctx = &self.d2d_context;
            ctx.BeginDraw();
            ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let hover_brush = ctx
                .CreateSolidColorBrush(&to_d2d_color(palette.hover_wash), None)
                .map_err(|e| format!("CreateSolidColorBrush(hover) failed: {e}"))?;

            for item in &layout.items {
                if hovered_index == Some(item.desktop_index) {
                    let hr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: item.hit_rect.x,
                            top: item.hit_rect.y,
                            right: item.hit_rect.x + item.hit_rect.width,
                            bottom: item.hit_rect.y + item.hit_rect.height,
                        },
                        radiusX: 4.0,
                        radiusY: 4.0,
                    };
                    ctx.FillRoundedRectangle(&hr, &hover_brush);
                }

                let vr = D2D_RECT_F {
                    left: item.visual_rect.x,
                    top: item.visual_rect.y,
                    right: item.visual_rect.x + item.visual_rect.width,
                    bottom: item.visual_rect.y + item.visual_rect.height,
                };

                match style {
                    BarStyle::Dots => {
                        let base = if item.is_active {
                            palette.active_fill
                        } else {
                            palette.inactive_fill
                        };
                        let color = base.with_alpha(item.opacity);
                        if let Ok(brush) = ctx.CreateSolidColorBrush(&to_d2d_color(color), None) {
                            let rr = D2D1_ROUNDED_RECT {
                                rect: vr,
                                radiusX: item.corner_radius,
                                radiusY: item.corner_radius,
                            };
                            ctx.FillRoundedRectangle(&rr, &brush);
                        }
                    }
                    BarStyle::Numbers | BarStyle::Names => {
                        if item.is_active {
                            let fill = palette.active_fill.with_alpha(item.opacity);
                            if let Ok(brush) = ctx.CreateSolidColorBrush(&to_d2d_color(fill), None) {
                                let rr = D2D1_ROUNDED_RECT {
                                    rect: vr,
                                    radiusX: item.corner_radius,
                                    radiusY: item.corner_radius,
                                };
                                ctx.FillRoundedRectangle(&rr, &brush);
                            }
                            if let (Some(fmt), Ok(text_brush)) = (
                                fmt_active.as_ref(),
                                ctx.CreateSolidColorBrush(&to_d2d_color(palette.active_text), None),
                            ) {
                                let wide: Vec<u16> = item.label.encode_utf16().collect();
                                ctx.DrawText(
                                    &wide,
                                    fmt,
                                    &vr,
                                    &text_brush,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        } else {
                            let text_color = palette.inactive_text.with_alpha(item.opacity);
                            if let (Some(fmt), Ok(text_brush)) = (
                                fmt_inactive.as_ref(),
                                ctx.CreateSolidColorBrush(&to_d2d_color(text_color), None),
                            ) {
                                let wide: Vec<u16> = item.label.encode_utf16().collect();
                                ctx.DrawText(
                                    &wide,
                                    fmt,
                                    &vr,
                                    &text_brush,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }

                            if item.show_occupied_subdot {
                                let dot_color = palette.inactive_fill.with_alpha(0.80);
                                if let Ok(dot_brush) =
                                    ctx.CreateSolidColorBrush(&to_d2d_color(dot_color), None)
                                {
                                    let radius = NUMBER_OCCUPIED_DOT_DIAMETER * 0.5;
                                    let cy = (item.visual_rect.y + item.visual_rect.height + 2.5)
                                        .min(item.hit_rect.y + item.hit_rect.height - radius - 1.0);
                                    let ellipse = D2D1_ELLIPSE {
                                        point: D2D_POINT_2F {
                                            x: item.visual_rect.center_x(),
                                            y: cy,
                                        },
                                        radiusX: radius,
                                        radiusY: radius,
                                    };
                                    ctx.FillEllipse(&ellipse, &dot_brush);
                                }
                            }
                        }
                    }
                }
            }

            if let Err(err) = ctx.EndDraw(None, None) {
                if is_device_lost(err.code().0) {
                    return Ok(RenderOutcome::DeviceLost);
                }
                return Err(format!("EndDraw failed: {err}"));
            }

            let hr = self.swap_chain.Present(0, DXGI_PRESENT(0));
            if hr.is_err() {
                if is_device_lost(hr.0) {
                    return Ok(RenderOutcome::DeviceLost);
                }
                return Err(format!("Present failed: {:?}", hr));
            }
        }

        Ok(RenderOutcome::Ok)
    }
}

fn to_d2d_color(c: RgbaColor) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn is_device_lost(code: i32) -> bool {
    code == DXGI_ERROR_DEVICE_REMOVED.0
        || code == DXGI_ERROR_DEVICE_RESET.0
        || code == D2DERR_RECREATE_TARGET
}

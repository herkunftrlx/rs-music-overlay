use crate::artwork::RgbaImage;
use crate::config::{Rgb, ScalePreset, ThemeMode};
use crate::layout::CardMetrics;
use crate::media::{PlaybackStatus, format_timestamp_ms};
use crate::state::RenderSnapshot;
use std::ptr::null_mut;
use std::sync::Arc;
use windows_numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_BRUSH_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_DASH,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINE_JOIN_ROUND,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Brush, ID2D1Factory, ID2D1LinearGradientBrush,
    ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{PCWSTR, w};

#[inline]
fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

const SUNSET_START: Rgb = Rgb::new(0xFF, 0xB2, 0x5B);
const SUNSET_END: Rgb = Rgb::new(0xC0, 0x79, 0xF2);
const DARK_GLASS_ACCENT: Rgb = Rgb::new(0xE2, 0xE8, 0xF0);
const MARQUEE_GAP_BASE_PX: f32 = 48.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameMeasure {
    pub title_width_px: f32,
    pub slot_width_px: f32,
}

struct DibSurface {
    mem_dc: HDC,
    hbm: HBITMAP,
    old_hbm: HGDIOBJ,
    bits: *mut u8,
    byte_len: usize,
    width: i32,
    height: i32,
}

impl DibSurface {
    fn new(width: i32, height: i32) -> windows::core::Result<Self> {
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = null_mut();
            let hbm = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old_hbm = SelectObject(mem_dc, HGDIOBJ(hbm.0));
            let _ = ReleaseDC(None, screen_dc);
            let byte_len = (width as usize) * (height as usize) * 4;
            Ok(Self {
                mem_dc,
                hbm,
                old_hbm,
                bits: bits as *mut u8,
                byte_len,
                width,
                height,
            })
        }
    }

    fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, self.byte_len) }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.byte_len) }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_hbm);
            let _ = DeleteObject(HGDIOBJ(self.hbm.0));
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

type CoverCacheKey = (u64, u32, u32);

struct SurfaceResources {
    metrics: CardMetrics,
    wic_bitmap: IWICBitmap,
    rt: ID2D1RenderTarget,
    dib: DibSurface,
    title_fmt: IDWriteTextFormat,
    artist_fmt: IDWriteTextFormat,
    time_left_fmt: IDWriteTextFormat,
    time_right_fmt: IDWriteTextFormat,
    cur_cover: Option<(CoverCacheKey, ID2D1Bitmap)>,
    prev_cover: Option<(CoverCacheKey, ID2D1Bitmap)>,
}

pub struct LayeredRenderer {
    wic_factory: IWICImagingFactory,
    d2d_factory: ID2D1Factory,
    dw_factory: IDWriteFactory,
    dashed_stroke: ID2D1StrokeStyle,
    surface: SurfaceResources,
}

fn color_f(rgb: Rgb, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: rgb.r as f32 / 255.0,
        g: rgb.g as f32 / 255.0,
        b: rgb.b as f32 / 255.0,
        a: alpha.clamp(0.0, 1.0),
    }
}

fn rgba_f(r: u8, g: u8, b: u8, alpha: f32) -> D2D1_COLOR_F {
    color_f(Rgb::new(r, g, b), alpha)
}

fn to_utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn create_text_format(
    dw_factory: &IDWriteFactory,
    family: PCWSTR,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    size: f32,
    align_right: bool,
    ellipsis: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    unsafe {
        let fmt = dw_factory
            .CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("tr-TR"),
            )
            .or_else(|_| {
                dw_factory.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("tr-TR"),
                )
            })?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        fmt.SetTextAlignment(if align_right {
            DWRITE_TEXT_ALIGNMENT_TRAILING
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        })?;
        if ellipsis {
            let sign = dw_factory.CreateEllipsisTrimmingSign(&fmt)?;
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            fmt.SetTrimming(&trim, &sign)?;
        }
        Ok(fmt)
    }
}

fn build_surface(
    wic_factory: &IWICImagingFactory,
    d2d_factory: &ID2D1Factory,
    dw_factory: &IDWriteFactory,
    scale: ScalePreset,
) -> windows::core::Result<SurfaceResources> {
    let metrics = CardMetrics::for_scale(scale);
    let w = metrics.window_w as u32;
    let h = metrics.window_h as u32;
    let s = metrics.scale;

    unsafe {
        let wic_bitmap = wic_factory.CreateBitmap(
            w,
            h,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapCacheOnDemand,
        )?;

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = d2d_factory.CreateWicBitmapRenderTarget(&wic_bitmap, &rt_props)?;
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

        let dib = DibSurface::new(metrics.window_w, metrics.window_h)?;

        let title_fmt = create_text_format(
            dw_factory,
            w!("Segoe UI Variable Display"),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            14.5 * s,
            false,
            false,
        )?;
        let artist_fmt = create_text_format(
            dw_factory,
            w!("Segoe UI Variable Text"),
            DWRITE_FONT_WEIGHT_REGULAR,
            12.0 * s,
            false,
            true,
        )?;
        let time_left_fmt = create_text_format(
            dw_factory,
            w!("Segoe UI Variable Text"),
            DWRITE_FONT_WEIGHT_MEDIUM,
            10.0 * s,
            false,
            false,
        )?;
        let time_right_fmt = create_text_format(
            dw_factory,
            w!("Segoe UI Variable Text"),
            DWRITE_FONT_WEIGHT_MEDIUM,
            10.0 * s,
            true,
            false,
        )?;

        Ok(SurfaceResources {
            metrics,
            wic_bitmap,
            rt,
            dib,
            title_fmt,
            artist_fmt,
            time_left_fmt,
            time_right_fmt,
            cur_cover: None,
            prev_cover: None,
        })
    }
}

fn upload_rgba_to_d2d(
    rt: &ID2D1RenderTarget,
    img: &RgbaImage,
) -> windows::core::Result<ID2D1Bitmap> {
    let mut pbgra = Vec::with_capacity(img.pixels.len());
    for px in img.pixels.as_chunks::<4>().0 {
        let a = px[3] as u16;
        let r = ((px[0] as u16 * a) / 255) as u8;
        let g = ((px[1] as u16 * a) / 255) as u8;
        let b = ((px[2] as u16 * a) / 255) as u8;
        pbgra.extend_from_slice(&[b, g, r, px[3]]);
    }

    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };

    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: img.width,
                height: img.height,
            },
            Some(pbgra.as_ptr() as *const core::ffi::c_void),
            img.width * 4,
            &props,
        )
    }
}

fn ensure_cover_bitmap(
    rt: &ID2D1RenderTarget,
    slot: &mut Option<(CoverCacheKey, ID2D1Bitmap)>,
    img: &Option<Arc<RgbaImage>>,
    hash: u64,
) -> Option<ID2D1Bitmap> {
    let Some(arc) = img else {
        *slot = None;
        return None;
    };
    let key = cover_cache_key(hash, arc.width, arc.height);
    if let Some((cached_key, bmp)) = slot
        && *cached_key == key
    {
        return Some(bmp.clone());
    }
    match upload_rgba_to_d2d(rt, arc) {
        Ok(bmp) => {
            *slot = Some((key, bmp.clone()));
            Some(bmp)
        }
        Err(_) => {
            *slot = None;
            None
        }
    }
}

fn create_linear_gradient(
    rt: &ID2D1RenderTarget,
    start: Vector2,
    end: Vector2,
    stops: &[D2D1_GRADIENT_STOP],
) -> windows::core::Result<ID2D1LinearGradientBrush> {
    unsafe {
        let collection = rt.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: start,
            endPoint: end,
        };
        let brush_props = D2D1_BRUSH_PROPERTIES {
            opacity: 1.0,
            transform: Matrix3x2::identity(),
        };
        rt.CreateLinearGradientBrush(&props, Some(&brush_props), &collection)
    }
}

impl LayeredRenderer {
    pub fn new(scale: ScalePreset) -> windows::core::Result<Self> {
        unsafe {
            let wic_factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_DASH,
                dashOffset: 0.0,
            };
            let dashed_stroke = d2d_factory.CreateStrokeStyle(&stroke_props, None)?;
            let surface = build_surface(&wic_factory, &d2d_factory, &dw_factory, scale)?;

            Ok(Self {
                wic_factory,
                d2d_factory,
                dw_factory,
                dashed_stroke,
                surface,
            })
        }
    }

    pub fn resize(&mut self, scale: ScalePreset) -> windows::core::Result<()> {
        let target = CardMetrics::for_scale(scale);
        if self.surface.metrics.window_w == target.window_w
            && self.surface.metrics.window_h == target.window_h
        {
            return Ok(());
        }
        self.surface = build_surface(
            &self.wic_factory,
            &self.d2d_factory,
            &self.dw_factory,
            scale,
        )?;
        Ok(())
    }

    pub fn metrics(&self) -> CardMetrics {
        self.surface.metrics
    }

    pub fn render_to_buffer(
        &mut self,
        frame: &RenderSnapshot,
        theme: ThemeMode,
    ) -> windows::core::Result<FrameMeasure> {
        let m = self.surface.metrics;
        let s = m.scale;
        let opacity = frame.opacity.clamp(0.0, 1.0);

        let cur_bmp = ensure_cover_bitmap(
            &self.surface.rt,
            &mut self.surface.cur_cover,
            &frame.cover,
            frame.cover_hash,
        );
        let prev_bmp = ensure_cover_bitmap(
            &self.surface.rt,
            &mut self.surface.prev_cover,
            &frame.prev_cover,
            frame.prev_cover_hash,
        );

        let accent = match theme {
            ThemeMode::Adaptive => frame.accent,
            ThemeMode::DarkGlass => DARK_GLASS_ACCENT,
            ThemeMode::Sunset => SUNSET_START,
        };

        // Kayan yazı geri bildirimi için başlık genişliğini önceden ölç
        let title_u16 = to_utf16(&frame.track_title);
        let title_layout = unsafe {
            self.dw_factory.CreateTextLayout(
                &title_u16,
                &self.surface.title_fmt,
                4096.0,
                28.0 * s,
            )?
        };
        let mut title_metrics = DWRITE_TEXT_METRICS::default();
        unsafe { title_layout.GetMetrics(&mut title_metrics)? };
        let title_width_px = title_metrics.widthIncludingTrailingWhitespace;
        let slot_width_px = m.text_w;

        let rt = &self.surface.rt;
        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            if frame.visible && opacity > 0.001 {
                rt.SetTransform(&Matrix3x2::translation(frame.slide_x * s, 0.0));

                let card_rect = D2D_RECT_F {
                    left: m.shadow_pad,
                    top: m.shadow_pad,
                    right: m.shadow_pad + m.card_w,
                    bottom: m.shadow_pad + m.card_h,
                };
                let card_rr = D2D1_ROUNDED_RECT {
                    rect: card_rect,
                    radiusX: m.corner_radius,
                    radiusY: m.corner_radius,
                };

                // 1. shadow_pad içinde çok katmanlı yumuşak dış gölge
                for (expand, y_off, alpha) in [
                    (6.5 * s, 3.0 * s, 0.06),
                    (4.5 * s, 2.2 * s, 0.10),
                    (2.5 * s, 1.4 * s, 0.14),
                    (1.0 * s, 0.8 * s, 0.18),
                ] {
                    let sh_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: card_rect.left - expand,
                            top: card_rect.top - expand + y_off,
                            right: card_rect.right + expand,
                            bottom: card_rect.bottom + expand + y_off,
                        },
                        radiusX: m.corner_radius + expand * 0.55,
                        radiusY: m.corner_radius + expand * 0.55,
                    };
                    let sh_brush = rt.CreateSolidColorBrush(&rgba_f(0, 0, 0, alpha * opacity), None)?;
                    rt.FillRoundedRectangle(&sh_rr, &sh_brush);
                }

                // 2. Koyu obsidyen yarı saydam cam dolgu
                let bg_brush = rt.CreateSolidColorBrush(&rgba_f(14, 16, 22, 0.84 * opacity), None)?;
                rt.FillRoundedRectangle(&card_rr, &bg_brush);

                // İç dekoratif katmanları yuvarlatılmış kart sınırına kırp
                let card_geo = self.d2d_factory.CreateRoundedRectangleGeometry(&card_rr)?;
                let card_layer = rt.CreateLayer(None)?;
                let card_layer_params = D2D1_LAYER_PARAMETERS {
                    contentBounds: card_rect,
                    geometricMask: std::mem::ManuallyDrop::new(Some(card_geo.into())),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                };
                rt.PushLayer(&card_layer_params, &card_layer);
                drop(std::mem::ManuallyDrop::into_inner(card_layer_params.geometricMask));

                // Üst kenarda hafif cam parlaklığı
                let sheen_stops = [
                    D2D1_GRADIENT_STOP { position: 0.0, color: rgba_f(255, 255, 255, 0.09 * opacity) },
                    D2D1_GRADIENT_STOP { position: 0.45, color: rgba_f(255, 255, 255, 0.0) },
                ];
                let sheen_brush = create_linear_gradient(
                    rt,
                    pt(card_rect.left, card_rect.top),
                    pt(card_rect.left, card_rect.bottom),
                    &sheen_stops,
                )?;
                rt.FillRectangle(&card_rect, &sheen_brush);

                // Albüm kapağı arkasında yumuşak dairesel ışıltı
                let glow_center = pt(
                    card_rect.left + m.cover_inset + m.cover_size * 0.5,
                    card_rect.top + m.card_h * 0.5,
                );
                let glow_stops = [
                    D2D1_GRADIENT_STOP { position: 0.0, color: color_f(accent, 0.22 * opacity) },
                    D2D1_GRADIENT_STOP { position: 1.0, color: color_f(accent, 0.0) },
                ];
                let glow_col = rt.CreateGradientStopCollection(&glow_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                let glow_props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: glow_center,
                    gradientOriginOffset: pt(0.0, 0.0),
                    radiusX: 115.0 * s,
                    radiusY: 75.0 * s,
                };
                let glow_brush = rt.CreateRadialGradientBrush(&glow_props, None, &glow_col)?;
                rt.FillRectangle(&card_rect, &glow_brush);

                rt.PopLayer();

                // 3. Vurgu rengiyle 1 px keskin iç çerçeve
                let rim_rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: card_rect.left + 0.5,
                        top: card_rect.top + 0.5,
                        right: card_rect.right - 0.5,
                        bottom: card_rect.bottom - 0.5,
                    },
                    radiusX: (m.corner_radius - 0.5).max(1.0),
                    radiusY: (m.corner_radius - 0.5).max(1.0),
                };
                let rim_brush: ID2D1Brush = match theme {
                    ThemeMode::Sunset => {
                        let stops = [
                            D2D1_GRADIENT_STOP { position: 0.0, color: color_f(SUNSET_START, 0.65 * opacity) },
                            D2D1_GRADIENT_STOP { position: 1.0, color: color_f(SUNSET_END, 0.65 * opacity) },
                        ];
                        create_linear_gradient(
                            rt,
                            pt(card_rect.left, card_rect.top),
                            pt(card_rect.right, card_rect.bottom),
                            &stops,
                        )?.into()
                    }
                    ThemeMode::DarkGlass => {
                        let stops = [
                            D2D1_GRADIENT_STOP { position: 0.0, color: color_f(DARK_GLASS_ACCENT, 0.28 * opacity) },
                            D2D1_GRADIENT_STOP { position: 1.0, color: color_f(DARK_GLASS_ACCENT, 0.09 * opacity) },
                        ];
                        create_linear_gradient(
                            rt,
                            pt(card_rect.left, card_rect.top),
                            pt(card_rect.left, card_rect.bottom),
                            &stops,
                        )?.into()
                    }
                    ThemeMode::Adaptive => {
                        let stops = [
                            D2D1_GRADIENT_STOP { position: 0.0, color: color_f(accent, 0.55 * opacity) },
                            D2D1_GRADIENT_STOP { position: 1.0, color: color_f(accent, 0.18 * opacity) },
                        ];
                        create_linear_gradient(
                            rt,
                            pt(card_rect.left, card_rect.top),
                            pt(card_rect.right, card_rect.bottom),
                            &stops,
                        )?.into()
                    }
                };
                rt.DrawRoundedRectangle(&rim_rect, &rim_brush, 1.0, None);

                // 4. Albüm kapağı (56x56 yuvarlatılmış kare) veya prosedürel müzik notası amblemi
                let cover_rect = D2D_RECT_F {
                    left: card_rect.left + m.cover_inset,
                    top: card_rect.top + m.cover_inset,
                    right: card_rect.left + m.cover_inset + m.cover_size,
                    bottom: card_rect.top + m.cover_inset + m.cover_size,
                };
                let cover_rr = D2D1_ROUNDED_RECT {
                    rect: cover_rect,
                    radiusX: m.cover_radius,
                    radiusY: m.cover_radius,
                };
                let cover_geo = self.d2d_factory.CreateRoundedRectangleGeometry(&cover_rr)?;
                let cover_layer = rt.CreateLayer(None)?;
                let cover_layer_params = D2D1_LAYER_PARAMETERS {
                    contentBounds: cover_rect,
                    geometricMask: std::mem::ManuallyDrop::new(Some(cover_geo.into())),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                };
                rt.PushLayer(&cover_layer_params, &cover_layer);
                drop(std::mem::ManuallyDrop::into_inner(cover_layer_params.geometricMask));

                if let Some(prev) = &prev_bmp
                    && frame.crossfade < 0.999
                {
                    let sz = prev.GetSize();
                    let src = center_square_crop_rect(sz.width, sz.height);
                    rt.DrawBitmap(
                        prev,
                        Some(&cover_rect),
                        (1.0 - frame.crossfade) * opacity,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        Some(&src),
                    );
                }
                if let Some(cur) = &cur_bmp {
                    let sz = cur.GetSize();
                    let src = center_square_crop_rect(sz.width, sz.height);
                    rt.DrawBitmap(
                        cur,
                        Some(&cover_rect),
                        frame.crossfade * opacity,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        Some(&src),
                    );
                } else {
                    self.draw_music_emblem(rt, cover_rect, accent, opacity, s)?;
                }

                rt.PopLayer();

                let cover_rim = rt.CreateSolidColorBrush(&rgba_f(255, 255, 255, 0.16 * opacity), None)?;
                rt.DrawRoundedRectangle(&cover_rr, &cover_rim, 1.0, None);

                // 5. Sağ içerik yığını (Başlık, Sanatçı + Durum, İlerleme/Zaman Damgaları)
                let tx = card_rect.left + m.text_x;
                let has_progress = frame.progress.is_some();
                let (title_y, artist_y) = if has_progress {
                    (card_rect.top + 10.0 * s, card_rect.top + 31.0 * s)
                } else {
                    (card_rect.top + 18.0 * s, card_rect.top + 40.0 * s)
                };

                // İsteğe bağlı kayan yazılı ve yatay kenar yumuşatmalı başlık
                let title_clip = D2D_RECT_F {
                    left: tx,
                    top: title_y - 2.0 * s,
                    right: tx + m.text_w,
                    bottom: title_y + 22.0 * s,
                };
                let title_brush = rt.CreateSolidColorBrush(&rgba_f(0xF6, 0xF8, 0xFC, opacity), None)?;
                if frame.marquee_active {
                    let left_alpha = marquee_left_fade_alpha(frame.marquee_offset_px);
                    let mask_stops = [
                        D2D1_GRADIENT_STOP { position: 0.0, color: rgba_f(255, 255, 255, left_alpha) },
                        D2D1_GRADIENT_STOP { position: 0.04, color: rgba_f(255, 255, 255, 1.0) },
                        D2D1_GRADIENT_STOP { position: 0.92, color: rgba_f(255, 255, 255, 1.0) },
                        D2D1_GRADIENT_STOP { position: 1.0, color: rgba_f(255, 255, 255, 0.0) },
                    ];
                    let mask_brush: ID2D1Brush = create_linear_gradient(
                        rt,
                        pt(title_clip.left, title_clip.top),
                        pt(title_clip.right, title_clip.top),
                        &mask_stops,
                    )?.into();
                    let mq_layer = rt.CreateLayer(None)?;
                    let mq_params = D2D1_LAYER_PARAMETERS {
                        contentBounds: title_clip,
                        geometricMask: std::mem::ManuallyDrop::new(None),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(Some(mask_brush)),
                        layerOptions: D2D1_LAYER_OPTIONS_NONE,
                    };
                    rt.PushLayer(&mq_params, &mq_layer);
                    drop(std::mem::ManuallyDrop::into_inner(mq_params.opacityBrush));

                    let off = frame.marquee_offset_px;
                    let cycle = title_width_px + MARQUEE_GAP_BASE_PX * s;
                    rt.DrawTextLayout(
                        pt(tx - off, title_y),
                        &title_layout,
                        &title_brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                    rt.DrawTextLayout(
                        pt(tx - off + cycle, title_y),
                        &title_layout,
                        &title_brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                    rt.PopLayer();
                } else {
                    rt.PushAxisAlignedClip(&title_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    rt.DrawTextLayout(
                        pt(tx, title_y),
                        &title_layout,
                        &title_brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                    rt.PopAxisAlignedClip();
                }

                // Sanatçı + sağa hizalı çalıyor ekolayzeri / duraklatma göstergesi
                let status_reserve = 22.0 * s;
                let artist_w = (m.text_w - status_reserve).max(24.0);
                let artist_u16 = to_utf16(&frame.artist);
                let artist_layout = self.dw_factory.CreateTextLayout(
                    &artist_u16,
                    &self.surface.artist_fmt,
                    artist_w,
                    18.0 * s,
                )?;
                let artist_brush = rt.CreateSolidColorBrush(&rgba_f(0xB8, 0xC0, 0xD2, opacity), None)?;
                rt.DrawTextLayout(
                    pt(tx, artist_y),
                    &artist_layout,
                    &artist_brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );

                // Mini durum rozeti (3 çubuklu ekolayzer veya duraklatma simgesi)
                let badge_right = tx + m.text_w;
                let badge_bottom = artist_y + 13.5 * s;
                if frame.status == PlaybackStatus::Playing && !frame.is_placeholder {
                    let bar_w = 2.4 * s;
                    let gap = 2.2 * s;
                    let max_h = 11.0 * s;
                    let min_h = 3.2 * s;
                    let eq_brush: ID2D1Brush = if theme == ThemeMode::Sunset {
                        let stops = [
                            D2D1_GRADIENT_STOP { position: 0.0, color: color_f(SUNSET_START, opacity) },
                            D2D1_GRADIENT_STOP { position: 1.0, color: color_f(SUNSET_END, opacity) },
                        ];
                        create_linear_gradient(
                            rt,
                            pt(badge_right - 14.0 * s, badge_bottom - max_h),
                            pt(badge_right, badge_bottom),
                            &stops,
                        )?.into()
                    } else {
                        rt.CreateSolidColorBrush(&color_f(accent, opacity), None)?.into()
                    };
                    for i in 0..3 {
                        let phase = frame.eq_phase_rad + (i as f32) * 2.1;
                        let frac = 0.5 + 0.5 * phase.sin();
                        let h = min_h + (max_h - min_h) * frac;
                        let bx = badge_right - (3.0 - i as f32) * bar_w - (2.0 - i as f32) * gap;
                        let bar_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: bx,
                                top: badge_bottom - h,
                                right: bx + bar_w,
                                bottom: badge_bottom,
                            },
                            radiusX: bar_w * 0.5,
                            radiusY: bar_w * 0.5,
                        };
                        rt.FillRoundedRectangle(&bar_rr, &eq_brush);
                    }
                } else {
                    let pause_brush = rt.CreateSolidColorBrush(&rgba_f(0x8C, 0x96, 0xAD, 0.85 * opacity), None)?;
                    let bar_w = 2.6 * s;
                    let bar_h = 9.5 * s;
                    let gap = 2.8 * s;
                    for i in 0..2 {
                        let bx = badge_right - (2.0 - i as f32) * bar_w - (1.0 - i as f32) * gap;
                        let bar_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: bx,
                                top: badge_bottom - bar_h,
                                right: bx + bar_w,
                                bottom: badge_bottom,
                            },
                            radiusX: 1.0 * s,
                            radiusY: 1.0 * s,
                        };
                        rt.FillRoundedRectangle(&bar_rr, &pause_brush);
                    }
                }

                // 6. İlerleme çubuğu ve kompakt hizalı zaman damgaları
                if let Some((pos_ms, dur_ms)) = frame.progress {
                    let bar_y = card_rect.top + 53.0 * s;
                    let bar_h = 3.0 * s;
                    let track_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: tx,
                            top: bar_y,
                            right: tx + m.text_w,
                            bottom: bar_y + bar_h,
                        },
                        radiusX: bar_h * 0.5,
                        radiusY: bar_h * 0.5,
                    };
                    let track_brush = rt.CreateSolidColorBrush(&rgba_f(255, 255, 255, 0.14 * opacity), None)?;
                    rt.FillRoundedRectangle(&track_rr, &track_brush);

                    let ratio = if dur_ms > 0 {
                        (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let fill_w = (m.text_w * ratio).max(if ratio > 0.0 { bar_h } else { 0.0 });
                    if fill_w > 0.0 {
                        let fill_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: tx,
                                top: bar_y,
                                right: tx + fill_w,
                                bottom: bar_y + bar_h,
                            },
                            radiusX: bar_h * 0.5,
                            radiusY: bar_h * 0.5,
                        };
                        let fill_brush: ID2D1Brush = if theme == ThemeMode::Sunset {
                            let stops = [
                                D2D1_GRADIENT_STOP { position: 0.0, color: color_f(SUNSET_START, opacity) },
                                D2D1_GRADIENT_STOP { position: 1.0, color: color_f(SUNSET_END, opacity) },
                            ];
                            create_linear_gradient(
                                rt,
                                pt(tx, bar_y),
                                pt(tx + m.text_w, bar_y),
                                &stops,
                            )?.into()
                        } else {
                            rt.CreateSolidColorBrush(&color_f(accent, opacity), None)?.into()
                        };
                        rt.FillRoundedRectangle(&fill_rr, &fill_brush);
                    }

                    let time_y = bar_y + 4.5 * s;
                    let time_brush = rt.CreateSolidColorBrush(&rgba_f(0x8C, 0x96, 0xAD, 0.92 * opacity), None)?;
                    let left_str = to_utf16(&format_timestamp_ms(pos_ms));
                    let right_str = to_utf16(&format_timestamp_ms(dur_ms));
                    let left_layout = self.dw_factory.CreateTextLayout(
                        &left_str,
                        &self.surface.time_left_fmt,
                        m.text_w * 0.5,
                        14.0 * s,
                    )?;
                    let right_layout = self.dw_factory.CreateTextLayout(
                        &right_str,
                        &self.surface.time_right_fmt,
                        m.text_w * 0.5,
                        14.0 * s,
                    )?;
                    rt.DrawTextLayout(
                        pt(tx, time_y),
                        &left_layout,
                        &time_brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                    rt.DrawTextLayout(
                        pt(tx + m.text_w * 0.5, time_y),
                        &right_layout,
                        &time_brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                }

                // 7. Taşıma Modu kesikli camgöbeği sürükleme çerçevesi
                if frame.move_mode {
                    let outline_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: card_rect.left - 2.0 * s,
                            top: card_rect.top - 2.0 * s,
                            right: card_rect.right + 2.0 * s,
                            bottom: card_rect.bottom + 2.0 * s,
                        },
                        radiusX: m.corner_radius + 2.0 * s,
                        radiusY: m.corner_radius + 2.0 * s,
                    };
                    let cyan = rt.CreateSolidColorBrush(&rgba_f(0x38, 0xBD, 0xF8, 0.95), None)?;
                    rt.DrawRoundedRectangle(&outline_rr, &cyan, 2.0 * s, &self.dashed_stroke);
                }
            }

            rt.EndDraw(None, None)?;

            // Premultiplied BGRA piksellerini WIC bitmap'ten yukarıdan aşağıya DIBSection'a kopyala
            let stride = (m.window_w as u32) * 4;
            let dst = self.surface.dib.pixels_mut();
            self.surface.wic_bitmap.CopyPixels(std::ptr::null(), stride, dst)?;
        }

        Ok(FrameMeasure {
            title_width_px,
            slot_width_px,
        })
    }

    fn draw_music_emblem(
        &self,
        rt: &ID2D1RenderTarget,
        rect: D2D_RECT_F,
        accent: Rgb,
        opacity: f32,
        s: f32,
    ) -> windows::core::Result<()> {
        unsafe {
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: color_f(accent, 0.30 * opacity) },
                D2D1_GRADIENT_STOP { position: 1.0, color: rgba_f(22, 26, 38, 0.92 * opacity) },
            ];
            let bg = create_linear_gradient(
                rt,
                pt(rect.left, rect.top),
                pt(rect.right, rect.bottom),
                &stops,
            )?;
            rt.FillRectangle(&rect, &bg);

            let cx = (rect.left + rect.right) * 0.5;
            let cy = (rect.top + rect.bottom) * 0.5;
            let ring_brush = rt.CreateSolidColorBrush(&color_f(accent, 0.35 * opacity), None)?;
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx, cy),
                    radiusX: 18.0 * s,
                    radiusY: 18.0 * s,
                },
                &ring_brush,
                1.2 * s,
                None,
            );

            // Minimalist çift sekizlik nota simgesi
            let note_brush = rt.CreateSolidColorBrush(&color_f(accent, 0.95 * opacity), None)?;
            let left_head = D2D1_ELLIPSE {
                point: pt(cx - 5.5 * s, cy + 6.5 * s),
                radiusX: 4.0 * s,
                radiusY: 3.1 * s,
            };
            let right_head = D2D1_ELLIPSE {
                point: pt(cx + 6.5 * s, cy + 4.5 * s),
                radiusX: 4.0 * s,
                radiusY: 3.1 * s,
            };
            rt.FillEllipse(&left_head, &note_brush);
            rt.FillEllipse(&right_head, &note_brush);
            rt.DrawLine(
                pt(cx - 2.0 * s, cy + 6.0 * s),
                pt(cx - 2.0 * s, cy - 8.5 * s),
                &note_brush,
                2.0 * s,
                None,
            );
            rt.DrawLine(
                pt(cx + 10.0 * s, cy + 4.0 * s),
                pt(cx + 10.0 * s, cy - 10.5 * s),
                &note_brush,
                2.0 * s,
                None,
            );
            rt.DrawLine(
                pt(cx - 2.5 * s, cy - 8.2 * s),
                pt(cx + 10.5 * s, cy - 10.4 * s),
                &note_brush,
                3.0 * s,
                None,
            );
            Ok(())
        }
    }

    pub fn present(&self, hwnd: HWND, x: i32, y: i32) -> windows::core::Result<()> {
        unsafe {
            let screen_dc = GetDC(None);
            let pt_dst = POINT { x, y };
            let size = SIZE {
                cx: self.surface.dib.width,
                cy: self.surface.dib.height,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let res = UpdateLayeredWindow(
                hwnd,
                Some(screen_dc),
                Some(&pt_dst),
                Some(&size),
                Some(self.surface.dib.mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ReleaseDC(None, screen_dc);
            res
        }
    }

    pub fn pixels_bgra(&self) -> &[u8] {
        self.surface.dib.pixels()
    }
}

pub fn cover_cache_key(hash: u64, width: u32, height: u32) -> (u64, u32, u32) {
    (hash, width, height)
}

pub fn center_square_crop_rect(width: f32, height: f32) -> D2D_RECT_F {
    let side = width.min(height).max(0.0);
    let left = (width - side) * 0.5;
    let top = (height - side) * 0.5;
    D2D_RECT_F {
        left,
        top,
        right: left + side,
        bottom: top + side,
    }
}

pub fn marquee_left_fade_alpha(offset_px: f32) -> f32 {
    if offset_px <= 0.5 { 1.0 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artwork::DEFAULT_ADAPTIVE_ACCENT;
    use crate::media::PlaybackStatus;

    fn sample_frame(move_mode: bool) -> RenderSnapshot {
        RenderSnapshot {
            visible: true,
            opacity: 1.0,
            slide_x: 0.0,
            crossfade: 1.0,
            prev_cover: None,
            prev_cover_hash: 0,
            track_title: "Hasret Rüzgârları — İğne Çiçek 🎵".into(),
            artist: "Müslüm Gürses".into(),
            status: PlaybackStatus::Playing,
            cover: None,
            cover_hash: 0,
            accent: DEFAULT_ADAPTIVE_ACCENT,
            progress: Some((84_000, 297_520)),
            marquee_offset_px: 0.0,
            marquee_active: false,
            eq_phase_rad: 1.2,
            move_mode,
            is_placeholder: false,
        }
    }

    #[test]
    fn renders_non_empty_premultiplied_glass_card_with_transparent_corners() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let mut r = LayeredRenderer::new(ScalePreset::Medium).unwrap();
        let measure = r.render_to_buffer(&sample_frame(false), ThemeMode::Adaptive).unwrap();
        assert!(measure.title_width_px > 50.0);
        let px = r.pixels_bgra();
        assert_eq!(px[3], 0);
        let w = r.metrics().window_w as usize;
        let center_alpha = px[(48 * w + 170) * 4 + 3];
        assert!(center_alpha >= 180);
    }

    #[test]
    fn renders_all_themes_scales_and_move_mode_without_error() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let mut r = LayeredRenderer::new(ScalePreset::Small).unwrap();
        for scale in [ScalePreset::Small, ScalePreset::Medium, ScalePreset::Large] {
            r.resize(scale).unwrap();
            for theme in [ThemeMode::Adaptive, ThemeMode::DarkGlass, ThemeMode::Sunset] {
                let mut f = sample_frame(true);
                f.progress = None;
                r.render_to_buffer(&f, theme).unwrap();
            }
        }
    }

    #[test]
    fn center_square_crop_rect_preserves_aspect_ratio_for_non_square_art() {
        let wide = center_square_crop_rect(480.0, 270.0);
        assert_eq!((wide.left, wide.top, wide.right, wide.bottom), (105.0, 0.0, 375.0, 270.0));
        let tall = center_square_crop_rect(200.0, 400.0);
        assert_eq!((tall.left, tall.top, tall.right, tall.bottom), (0.0, 100.0, 200.0, 300.0));
        let sq = center_square_crop_rect(300.0, 300.0);
        assert_eq!((sq.left, sq.top, sq.right, sq.bottom), (0.0, 0.0, 300.0, 300.0));
    }

    #[test]
    fn stationary_marquee_keeps_left_edge_unmasked() {
        assert_eq!(marquee_left_fade_alpha(0.0), 1.0);
        assert_eq!(marquee_left_fade_alpha(0.2), 1.0);
        assert_eq!(marquee_left_fade_alpha(4.0), 0.0);
    }

    #[test]
    fn cover_cache_key_uses_content_hash_not_raw_pointer() {
        // cover_cache_key yardımcısının aynı boyutlarda farklı hash değerlerini ayırt ettiğini doğrula
        assert_ne!(cover_cache_key(111, 64, 64), cover_cache_key(222, 64, 64));
        assert_eq!(cover_cache_key(111, 64, 64), cover_cache_key(111, 64, 64));
    }
}

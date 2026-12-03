# rs-music-overlay Uygulama Planı

> **Ajanlar için not:** Bu planı görev görev uygulamak için adım adım geliştirme ve test güdümlü (TDD) disiplinini izleyin. Takip için onay kutusu (`- [ ]`) sözdizimini kullanın.

**Amaç:** Windows SMTC ve `UpdateLayeredWindow` üzerinde çalışan yazılım tabanlı Direct2D/DirectWrite/WIC kullanan, tek başına taşınabilir, tıklama geçiren (*click-through*) ve odak çalmayan sağ üst "Şu An Çalan" bilgi katmanı `rs-music-overlay`'i geliştirmek.

**Mimari:** Saf alan mantığını (`config`, `layout`, `artwork`, `media`, `state`) Win32/WinRT adaptörlerinden ayrıştırarak test edilebilir bir kütüphane paketinde (`src/lib.rs`) topla. WinRT SMTC ve WIC albüm kapağı çözümlemeyi ayrı bir COM MTA arka plan iş parçacığında (`src/smtc.rs`) çalıştırıp değiştirilemez anlık görüntüleri Win32 STA arayüz iş parçacığına (`src/main.rs`) aktar. Arayüz iş parçacığı çerçeveleri yazılım Direct2D `IWICBitmap` üzerinde premultiplied BGRA olarak çizer (`src/render.rs`), yeniden kullanılabilir yukarıdan aşağıya `DIBSection` üzerinden `UpdateLayeredWindow` ile ekrana basar ve prosedürel sistem tepsisi simgesi ile genel kısayollar aracılığıyla (`src/tray.rs`) yönetilir.

**Teknoloji Yığını:** Rust (`edition = "2024"`), `windows = "0.62.2"` (WinRT `Media_Control` + `Storage_Streams`, Win32 Direct2D/DirectWrite/WIC/GDI/Shell/HiDpi), `serde = "1.0"`, `serde_json = "1.0"`.

**Şartname:** `docs/superpowers/specs/2026-11-20-music-overlay-design.md`

---

## Genel Kısıtlar

- Saf idiyomatik Rust (`edition = "2024"`), sıfır C/C++ dosyası, sıfır oyun süreci enjeksiyonu/kancalaması, sıfır WebView2/Node/.NET bağımlılığı.
- Release profili: `opt-level = 3`, `lto = "thin"`, `strip = true`, `panic = "abort"`; uygulama giriş noktası `#![cfg_attr(not(test), windows_subsystem = "windows")]` kullanır.
- Pencere stilleri: Kilitliyken `WS_POPUP` ile `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`; asla odak çalmaz, `Alt+Tab` veya görev çubuğunda görünmez.
- Birincil monitör değişmezi: DWM'nin ikincil monitör `\\.\DISPLAY2` (`X = -1440`) yüzünden 144 Hz'den 60 Hz'e düşmemesi için katman penceresi koordinatları **MUTLAKA** Birincil Monitör sınırları (`\\.\DISPLAY1`, örn. `0..1920, 0..1080`) içinde kalmalıdır.
- Yalnızca yazılım çizimi (`D2D1_RENDER_TARGET_TYPE_SOFTWARE` + `IWICBitmap` `GUID_WICPixelFormat32bppPBGRA` + yeniden kullanılabilir yukarıdan aşağıya `CreateDIBSection` + `UpdateLayeredWindow(ULW_ALPHA, AC_SRC_ALPHA)`), sıfır GPU kuyruğu tahsisi, deterministik RAII kaynak temizliği.
- COM apartment ayrımı: Arayüz iş parçacığında STA (`COINIT_APARTMENTTHREADED`), SMTC işçi iş parçacığında MTA (`COINIT_MULTITHREADED`).
- Uyarlanabilir çizim hızı: Gizli veya sabit duraklatılmışken `0 Hz` (zamanlayıcı yok), kayan yazı/geçiş olmadan çalarken `10 Hz`, aktif geçiş veya kayan yazı sırasında `30 Hz`.
- Türkçe tepsi menü etiketleri (`Göster / Gizle (Ctrl+Alt+M)`, `Konumu Taşı / Kilitle (Ctrl+Alt+L)`, `Sağ Üste Sıfırla`, `Duraklatınca Gizle`, `Kaynak` -> `Tüm Medyalar` / `Sadece Spotify`, `Tema` -> `Kapak Rengi (Uyarlanabilir)` / `Koyu Cam` / `Gün Batımı`, `Boyut` -> `Küçük` / `Orta` / `Büyük`, `Çıkış`) ve tam Türkçe/emoji Unicode çizimi (`D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT`).
- `.exe` yanında taşınabilir yapılandırma `MusicOverlayConfig.json` (atomik geçici dosya + değiştirme), Windows başlangıç kayıt defterinde değişiklik yok, tek örnek kilidi `Local\DenizRsMusicOverlaySingleInstance`.

## İnceleme Odağı

1. **Boş/boşluklu veya Türkçe/emoji yoğunluklu SMTC metinleri (`title = ""` veya `"Hasret Rüzgârları 🎵"`):** Başlığı boş hayalet oturumlar atlanmalı (veya başlık olmadan aktifse `"Bilinmeyen Parça"` gösterilmeli); Unicode dizeler UTF-8 sınırlarında asla paniklememeli ve eksiksiz çizilmelidir (Görev 4 ve 7).
2. **Bayat/ileri tarihli `LastUpdatedTime`, `position > end_time` veya `end_time == 0`:** Zaman kestirimi `Duration` taşması yapmamalı, `[0, duration]` aralığını aşmamalı ve süresi sıfır olan canlı yayınlarda sıfıra bölme hatası olmadan ilerleme çubuğunu gizlemelidir (Görev 4 ve 7).
3. **Gerçekten koyu albüm kapakları ile Spotify'ın 33 px siyah SMTC kenarlık çerçevesi:** Kırpıcı simetrik tekdüze koyu çerçeveleri temizlemeli (300×300 -> 234×234), ancak tamamı siyah/koyu bir albüm kapağını %64 boyutunun altına düşürmemelidir (Görev 3).
4. **Bozuk/sınır dışı yapılandırma veya ekran küçülmesi (`margin_right = -9999`, yarıda kesilmiş JSON, çoklu monitörde negatif X):** Yapılandırma yükleyici paniklemeden düzeltmeli ve konumu `X < 0` bölgesine taşırmadan Birincil Monitör `RECT` içine sıkıştırmalıdır (Görev 1 ve 2).
5. **Küçük resim akışı hatası / kaybolan SMTC oturumu / başlangıçta başka uygulama tarafından kapılmış genel kısayol:** Okunamayan kapaklar prosedürel müzik notası amblemine dönmeli, kapanan oturumlar işçiyi çökertmemeli ve çakışan `RegisterHotKey` (`Ctrl+Alt+M` / `Ctrl+Alt+L`) kritik hata vermeden tepsi kontrollerini çalışır bırakmalıdır (Görev 6 ve 8).

---

## Dosya Yapısı

- `Cargo.toml` — Paket meta verisi, `windows = "0.62.2"` kesin özellikleri, `serde` + `serde_json`, release profili, `[lib]` + `[[bin]]`.
- `.gitignore` — `/target`, `MusicOverlayConfig.json`, `*.tmp` dosyalarını yoksayar.
- `src/lib.rs` — Açık modülleri dışa aktarır (`artwork`, `config`, `fallback`, `layout`, `media`, `render`, `smtc`, `state`, `tray`).
- `src/config.rs` — `OverlayConfig`, `ThemeMode`, `ScalePreset`, `SourceFilter`, `Rgb`, atomik yapılandırma kaydı ve değer düzeltme.
- `src/layout.rs` — `Rect`, `CardMetrics`, birincil monitör sabitleme, sürüklemeden kenar boşluğuna dönüşüm, sıkı sınırlandırma.
- `src/artwork.rs` — `RgbaImage`, simetrik siyah kenarlık kırpıcı, baskın canlı vurgu rengi çıkarımı (HSL sınırlandırma), FNV-1a kapak byte özeti.
- `src/media.rs` — `PlaybackStatus`, `RawSession`, `MediaTimeline`, `MediaSnapshot`, çoklu oturum öncelik seçimi, zaman kestirimi, zaman damgası biçimlendirme.
- `src/state.rs` — `OverlayStateMachine`, `AnimationFrame`, `VisibilityPhase`, `MarqueeState`, `RedrawCadence`: göster/gizle kayma ve solma, parça çapraz geçişi, 5 sn duraklama soluklaşması -> 300 ms kaybolma, elle gizleme, Taşıma Modu önizlemesi, kayan yazı.
- `src/smtc.rs` — MTA COM SMTC işçi iş parçacığı, WinRT olay abonelikleri + yedek yoklama, WIC bellek içi kapak çözümleme + tekilleştirme önbelleği, `mpsc` + `WM_APP_MEDIA_UPDATE`.
- `src/render.rs` — Yazılım Direct2D + DirectWrite + WIC `LayeredRenderer`, premultiplied BGRA `IWICBitmap`, yeniden kullanılabilir yukarıdan aşağıya `DIBSection`, `UpdateLayeredWindow`, Cam Hap + 3 tema + Taşıma Modu çerçevesi + testler için ekran dışı çizim yardımcısı.
- `src/tray.rs` — Bellekte prosedürel `HICON`, `Shell_NotifyIconW` RAII tepsi yöneticisi, Türkçe açılır menü ve komut kimlikleri.
- `src/main.rs` — Tek örnek kilidi, Per-Monitor V2 DPI, STA COM başlatma, tıklama geçiren en üstte `HWND`, güvenli kısayollar, Taşıma Modu sürükleme/kilitleme, `HWND_TOPMOST` gözcüsü, ekran değişikliği yönetimi, uyarlanabilir zamanlayıcı döngüsü.

---

### Görev 1: Proje İskeleti ve Taşınabilir Yapılandırma (`src/config.rs`)

**Dosyalar:**
- Oluştur: `Cargo.toml`
- Oluştur: `.gitignore`
- Oluştur: `src/lib.rs`
- Oluştur: `src/config.rs`

**Arayüzler:**
- Tüketir: yok
- Üretir:
  - `pub struct Rgb { pub r: u8, pub g: u8, pub b: u8 }`
  - `pub enum ThemeMode { Adaptive, DarkGlass, Sunset }`
  - `pub enum ScalePreset { Small, Medium, Large }` ve `pub fn factor(self) -> f32` (`0.85`, `1.0`, `1.2`)
  - `pub enum SourceFilter { AllMedia, SpotifyOnly }`
  - `pub struct OverlayConfig { pub margin_right: i32, pub margin_top: i32, pub auto_hide_on_pause: bool, pub source_filter: SourceFilter, pub theme: ThemeMode, pub scale: ScalePreset }`
  - `impl OverlayConfig`:
    - `pub fn default() -> Self` (`margin_right: 20`, `margin_top: 20`, `auto_hide_on_pause: true`, `AllMedia`, `Adaptive`, `Medium`)
    - `pub fn sanitized(self) -> Self` (`margin_right` ve `margin_top` değerlerini `0..=16384` aralığına sıkıştırır)
    - `pub fn from_json_or_default(raw: &str) -> Self`
    - `pub fn load_from_path(path: &Path) -> Self`
    - `pub fn save_atomic(&self, path: &Path) -> std::io::Result<()>`
    - `pub fn default_config_path() -> PathBuf` (`<exe_dir>/MusicOverlayConfig.json` döndürür, yoksa `./MusicOverlayConfig.json` yoluna düşer)

- [ ] **Adım 1: Git deposunu başlat ve `Cargo.toml`, `.gitignore` ile `src/lib.rs` dosyalarını oluştur**

`<proje-dizini>\rs-music-overlay` dizininde git başlat, mevcut `docs/superpowers/specs/2026-11-20-music-overlay-design.md` dosyasını commit et ve şunları oluştur:
- `Cargo.toml`: `name = "rs-music-overlay"`, `version = "0.1.0"`, `edition = "2024"`, `[lib]`, `[[bin]]`, `[profile.release]` (`opt-level = 3`, `lto = "thin"`, `strip = true`, `panic = "abort"`), `serde = { version = "1.0", features = ["derive"] }`, `serde_json = "1.0"` ve ilgili `windows = "0.62.2"` özellikleri.
- `.gitignore`: `/target`, `MusicOverlayConfig.json`, `*.tmp` yoksayılır.
- `src/lib.rs`: `pub mod config;` dışa aktarılır.

- [ ] **Adım 2: `src/config.rs` içinde başarısız olacak yapılandırma testlerini yaz**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let cfg = OverlayConfig::default();
        assert_eq!(cfg.margin_right, 20);
        assert_eq!(cfg.margin_top, 20);
        assert!(cfg.auto_hide_on_pause);
        assert_eq!(cfg.source_filter, SourceFilter::AllMedia);
        assert_eq!(cfg.theme, ThemeMode::Adaptive);
        assert_eq!(cfg.scale, ScalePreset::Medium);
        assert!((ScalePreset::Small.factor() - 0.85).abs() < 1e-6);
        assert!((ScalePreset::Medium.factor() - 1.0).abs() < 1e-6);
        assert!((ScalePreset::Large.factor() - 1.2).abs() < 1e-6);
    }

    #[test]
    fn corrupt_or_partial_json_falls_back_cleanly() {
        let corrupt = OverlayConfig::from_json_or_default("{geçersiz json");
        assert_eq!(corrupt, OverlayConfig::default());

        let partial = OverlayConfig::from_json_or_default(r#"{"theme":"Sunset","margin_right":-9999}"#);
        assert_eq!(partial.theme, ThemeMode::Sunset);
        assert_eq!(partial.margin_right, 0);
        assert_eq!(partial.margin_top, 20);
        assert!(partial.auto_hide_on_pause);
    }

    #[test]
    fn atomic_save_and_reload_round_trips_without_leaving_temp_file() {
        let dir = std::env::temp_dir().join(format!("rs_music_cfg_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MusicOverlayConfig.json");

        let cfg = OverlayConfig {
            margin_right: 42,
            margin_top: 18,
            auto_hide_on_pause: false,
            source_filter: SourceFilter::SpotifyOnly,
            theme: ThemeMode::DarkGlass,
            scale: ScalePreset::Large,
        };
        cfg.save_atomic(&path).unwrap();
        let loaded = OverlayConfig::load_from_path(&path);
        assert_eq!(loaded, cfg);
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
```

- [ ] **Adım 3: Testlerin başarısız olduğunu doğrula**

Çalıştır: `cargo test --lib config`
Beklenen: BAŞARISIZ (uygulanmamış öğeler / `src/config.rs` derleme hataları).

- [ ] **Adım 4: `src/config.rs` dosyasını uygula**

`OverlayConfig` üzerinde `#[serde(default)]` kullanarak eksik alanların varsayılanlara dönmesini sağla; `sanitized()` ile kenar boşluklarını `0..=16384` aralığına sıkıştır ve `save_atomic` ile önce `<path>.tmp` dosyasına yazıp diske eşitledikten (`sync_all`) sonra atomik olarak yeniden adlandır.

- [ ] **Adım 5: Testlerin geçtiğini doğrula**

Çalıştır: `cargo test --lib config`
Beklenen: BAŞARILI (`3 passed; 0 failed`).

- [ ] **Adım 6: Commit**

```powershell
git add .gitignore Cargo.toml Cargo.lock docs/superpowers/specs/2026-11-20-music-overlay-design.md src/lib.rs src/config.rs
git commit -m "feat: crate iskeleti ve taşınabilir yapılandırma eklendi"
```

---

### Görev 2: Birincil Monitör Yerleşimi ve Sınırlandırma (`src/layout.rs`)

**Dosyalar:**
- Oluştur: `src/layout.rs`
- Değiştir: `src/lib.rs` (`pub mod layout;` ekle)

**Arayüzler:**
- Tüketir: `crate::config::ScalePreset`
- Üretir:
  - `pub struct Rect { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }` ve `pub fn width(self) -> i32`, `pub fn height(self) -> i32`
  - `pub struct CardMetrics { pub scale: f32, pub card_w: f32, pub card_h: f32, pub shadow_pad: f32, pub window_w: i32, pub window_h: i32, pub corner_radius: f32, pub cover_size: f32, pub cover_inset: f32, pub cover_radius: f32, pub text_x: f32, pub text_w: f32 }`
  - `impl CardMetrics { pub fn for_scale(scale: ScalePreset) -> Self }` — temel görsel kart `320.0 × 76.0`, `shadow_pad = 10.0`, `corner_radius = 16.0`, `cover_size = 56.0`, `cover_inset = 10.0`, `cover_radius = 10.0`, `text_x = 78.0`, `text_w = 228.0` değerlerini ölçekler; `window_w = (card_w + 2*shadow_pad).round() as i32`, `window_h = (card_h + 2*shadow_pad).round() as i32`.
  - `pub fn compute_window_pos(monitor: Rect, metrics: CardMetrics, margin_right: i32, margin_top: i32) -> (i32, i32)` — **görsel kartı** monitörün sağ üst kenarından `(margin_right, margin_top)` içeri konumlandırır (`shadow_pad` telafisiyle), ardından dış katman pencere dikdörtgenini `x >= monitor.left`, `x + window_w <= monitor.right`, `y >= monitor.top`, `y + window_h <= monitor.bottom` olacak biçimde `monitor` içine sıkıştırır.
  - `pub fn clamp_window_pos(monitor: Rect, window_w: i32, window_h: i32, x: i32, y: i32) -> (i32, i32)`
  - `pub fn window_pos_to_margins(monitor: Rect, metrics: CardMetrics, x: i32, y: i32) -> (i32, i32)` — sürüklenen dış pencere `(x, y)` konumunu negatif olmayan görsel `(margin_right, margin_top)` değerlerine geri çevirir.

- [ ] **Adım 1: `src/layout.rs` içinde başarısız olacak yerleşim testlerini yaz**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY_1080P: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };

    #[test]
    fn medium_metrics_match_spec() {
        let m = CardMetrics::for_scale(ScalePreset::Medium);
        assert_eq!((m.card_w, m.card_h), (320.0, 76.0));
        assert_eq!((m.window_w, m.window_h), (340, 96));
        assert_eq!((m.cover_size, m.cover_inset, m.text_x, m.text_w), (56.0, 10.0, 78.0, 228.0));
    }

    #[test]
    fn default_top_right_anchor_leaves_exact_20px_visual_inset() {
        let m = CardMetrics::for_scale(ScalePreset::Medium);
        let (x, y) = compute_window_pos(PRIMARY_1080P, m, 20, 20);
        // Görsel kart sol = x + 10 = 1580 -> sağ = 1900 (1920'den 20px içeride)
        // Görsel kart üst = y + 10 = 20   (0'dan 20px aşağıda)
        assert_eq!((x, y), (1570, 10));
    }

    #[test]
    fn clamping_prevents_crossing_onto_left_secondary_monitor() {
        let m = CardMetrics::for_scale(ScalePreset::Medium);
        // Soldaki ikincil monitöre (X = -500) sürükleme girişimi X = 0 sınırına sıkışmalı
        let (x, y) = clamp_window_pos(PRIMARY_1080P, m.window_w, m.window_h, -500, -40);
        assert_eq!((x, y), (0, 0));

        // Çok büyük kenar boşlukları veya ekran küçülmesi Birincil Monitör dışına taşamaz
        let (cx, cy) = compute_window_pos(PRIMARY_1080P, m, 5000, 5000);
        assert_eq!(cx, 0);
        assert_eq!(cy, 1080 - m.window_h);
    }

    #[test]
    fn drag_to_margins_round_trips_for_all_scales() {
        for preset in [ScalePreset::Small, ScalePreset::Medium, ScalePreset::Large] {
            let m = CardMetrics::for_scale(preset);
            let (x, y) = compute_window_pos(PRIMARY_1080P, m, 36, 28);
            let (mr, mt) = window_pos_to_margins(PRIMARY_1080P, m, x, y);
            assert_eq!((mr, mt), (36, 28));
        }
    }
}
```

- [ ] **Adım 2: Testlerin başarısız olduğunu doğrula**

Çalıştır: `cargo test --lib layout`
Beklenen: BAŞARISIZ.

- [ ] **Adım 3: `src/layout.rs` modülünü uygula ve `src/lib.rs` içine ekle**

`Rect`, `CardMetrics::for_scale`, `clamp_window_pos`, `compute_window_pos` ve `window_pos_to_margins` fonksiyonlarını uygula.

- [ ] **Adım 4: Testlerin geçtiğini doğrula**

Çalıştır: `cargo test --lib layout`
Beklenen: BAŞARILI (`4 passed; 0 failed`).

- [ ] **Adım 5: Commit**

```powershell
git add src/lib.rs src/layout.rs
git commit -m "feat: birincil monitör yerleşim metrikleri ve sıkı sınırlandırma eklendi"
```

---

### Görev 3: Albüm Kapağı Kenarlık Kırpıcı ve Uyarlanabilir Vurgu Rengi Çıkarımı (`src/artwork.rs`)

**Dosyalar:**
- Oluştur: `src/artwork.rs`
- Değiştir: `src/lib.rs` (`pub mod artwork;` ekle)

**Arayüzler:**
- Tüketir: `crate::config::Rgb`
- Üretir:
  - `pub const DEFAULT_ADAPTIVE_ACCENT: Rgb = Rgb { r: 138, g: 164, b: 255 };` (buz mavisi-mor varsayılan vurgu rengi)
  - `pub struct RgbaImage { pub width: u32, pub height: u32, pub pixels: Vec<u8> }` (`RGBA8`, `len == width * height * 4`)
  - `pub fn hash_bytes(bytes: &[u8]) -> u64` (kapak tekilleştirme için 64-bit FNV-1a özeti)
  - `pub fn crop_letterbox(img: &RgbaImage) -> RgbaImage` — Spotify'ın 300×300 kapaklarındaki 33 px siyah çerçeve gibi simetrik koyu kenarlık kalınlıklarını (`max_channel <= 14`) tarar; güvenlik korumaları uygular: kenar başına en fazla `%18` kırpma, kalan boyut en az `%64` olmalı ve tamamı koyu/siyah bir kapağı asla yok etmemelidir.
  - `pub fn extract_accent_color(img: &RgbaImage) -> Rgb` — kırpılmış görseldeki pikselleri örnekler; siyaha çok yakın (`luma < 28`), beyaza çok yakın (`luma > 235`) ve gri (`saturation < 0.16`) pikselleri eler, doygunluk ağırlıklı baskın renk tonu sepetini seçer, HSL doygunluğunu `[0.48, 0.85]` ve parlaklığını `[0.54, 0.72]` aralığına sıkıştırarak kenar ışıltısı ve ilerleme çubuğunun koyu cam üzerinde okunaklı kalmasını sağlar; kromatik piksel yoksa `DEFAULT_ADAPTIVE_ACCENT` döndürür.

- [ ] **Adım 1: `src/artwork.rs` içinde başarısız olacak kapak testlerini yaz**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn solid_img(w: u32, h: u32, r: u8, g: u8, b: u8) -> RgbaImage {
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
        RgbaImage { width: w, height: h, pixels }
    }

    #[test]
    fn strips_spotify_33px_black_border_on_300x300_cover() {
        let mut img = solid_img(300, 300, 2, 2, 2);
        for y in 33..267 {
            for x in 33..267 {
                let i = ((y * 300 + x) * 4) as usize;
                img.pixels[i..i + 4].copy_from_slice(&[210, 80, 45, 255]);
            }
        }
        let cropped = crop_letterbox(&img);
        assert_eq!((cropped.width, cropped.height), (234, 234));
        assert_eq!(&cropped.pixels[0..3], &[210, 80, 45]);
    }

    #[test]
    fn preserves_legitimately_all_black_or_dark_cover_art() {
        let dark = solid_img(300, 300, 5, 5, 6);
        let cropped = crop_letterbox(&dark);
        assert_eq!((cropped.width, cropped.height), (300, 300));
    }

    #[test]
    fn extracts_readable_vibrant_accent_and_falls_back_on_grayscale() {
        let red_cover = solid_img(64, 64, 180, 20, 30);
        let accent = extract_accent_color(&red_cover);
        assert!(accent.r > accent.g && accent.r > accent.b);
        // Koyu obsidyen cam üzerinde net okunacak kadar parlak olmalı
        assert!(accent.r >= 160);

        let gray_cover = solid_img(64, 64, 90, 90, 90);
        assert_eq!(extract_accent_color(&gray_cover), DEFAULT_ADAPTIVE_ACCENT);
    }

    #[test]
    fn hash_bytes_is_deterministic_and_distinguishes_inputs() {
        assert_eq!(hash_bytes(b"kapak-a"), hash_bytes(b"kapak-a"));
        assert_ne!(hash_bytes(b"kapak-a"), hash_bytes(b"kapak-b"));
    }
}
```

- [ ] **Adım 2: Testlerin başarısız olduğunu doğrula**

Çalıştır: `cargo test --lib artwork`
Beklenen: BAŞARISIZ.

- [ ] **Adım 3: `src/artwork.rs` modülünü uygula ve `src/lib.rs` içine ekle**

`RgbaImage`, `hash_bytes`, `crop_letterbox` ve `extract_accent_color` fonksiyonlarını uygula.

- [ ] **Adım 4: Testlerin geçtiğini doğrula**

Çalıştır: `cargo test --lib artwork`
Beklenen: BAŞARILI (`4 passed; 0 failed`).

- [ ] **Adım 5: Commit**

```powershell
git add src/lib.rs src/artwork.rs
git commit -m "feat: Spotify kenarlık kırpıcı ve uyarlanabilir vurgu çıkarımı eklendi"
```

---

### Görev 4: Medya Oturum Seçimi ve Zaman Çizelgesi Kestirimi (`src/media.rs`)

**Dosyalar:**
- Oluştur: `src/media.rs`
- Değiştir: `src/lib.rs` (`pub mod media;` ekle)

**Arayüzler:**
- Tüketir: `crate::config::{Rgb, SourceFilter}`, `crate::artwork::RgbaImage`
- Üretir:
  - `pub enum PlaybackStatus { Playing, Paused, Stopped }`
  - `pub struct MediaTimeline { pub start_ms: u64, pub position_ms: u64, pub end_ms: u64, pub last_updated_unix_ms: i64, pub playback_rate: f64 }`
  - `pub struct RawSession { pub app_id: String, pub is_current: bool, pub status: PlaybackStatus, pub title: String, pub artist: String, pub album: String, pub timeline: MediaTimeline, pub updated_order: u64, ... }`
  - `pub struct MediaSnapshot { pub app_id: String, pub status: PlaybackStatus, pub title: String, pub artist: String, pub album: String, pub timeline: MediaTimeline, pub cover: Option<Arc<RgbaImage>>, pub cover_hash: u64, pub accent: Rgb }`
  - `pub fn select_best_session<'a>(sessions: &'a [RawSession], filter: SourceFilter, last_active_app: Option<&str>) -> Option<&'a RawSession>`
    - `SourceFilter` uygular (`SpotifyOnly` yalnızca `"spotify"` içerenleri kabul eder).
    - Başlığı boş ve `Playing` olmayan hayalet oturumları atlar; başlığı boş ama `Playing` ise `"Bilinmeyen Parça"` gösterebilmek için korur.
    - Öncelik: aktif ses çıkışı + `Playing` + güncellik + SMTC önceliği, ardından `Paused` için son aktif uygulama / mevcut oturum.
  - `pub fn normalize_title(raw: &str) -> String` (kırpar; boşsa `"Bilinmeyen Parça"` döndürür).
  - `pub fn extrapolate_position_ms(timeline: &MediaTimeline, status: PlaybackStatus, now_unix_ms: i64) -> Option<(u64, u64)>`
    - `timeline.end_ms <= timeline.start_ms` ise `None` döndürür (canlı yayın / bilinmeyen süre).
    - `duration = end_ms - start_ms` ve `pos = position_ms.saturating_sub(start_ms)` hesaplar; `Playing` iken geçen süreyi `rate.clamp(0.0, 4.0)` ile çarpıp ekler ve `0..=duration` aralığına sıkıştırır; `Paused`/`Stopped` iken dondurulmuş değer döndürür.
  - `pub fn format_timestamp_ms(ms: u64) -> String` (1 saat altında `"d:ss"`, 1 saat ve üzerinde `"s:dd:ss"`).

- [ ] **Adım 1: `src/media.rs` içinde başarısız olacak medya testlerini yaz**
- [ ] **Adım 2: Testlerin başarısız olduğunu doğrula** (`cargo test --lib media` -> BAŞARISIZ)
- [ ] **Adım 3: `src/media.rs` modülünü uygula ve `src/lib.rs` içine ekle**
- [ ] **Adım 4: Testlerin geçtiğini doğrula** (`cargo test --lib media` -> BAŞARILI)
- [ ] **Adım 5: Commit**

---

### Görev 5: Animasyon, Kayan Yazı ve Otomatik Gizleme Durum Makinesi (`src/state.rs`)

**Dosyalar:**
- Oluştur: `src/state.rs`
- Değiştir: `src/lib.rs` (`pub mod state;` ekle)

**Sabitlenen Şartname Zamanlamaları:**
- Görünme/kayma geçişi: `220 ms` kübik ease-out, sağdan `8.0 px` kayma (`+8.0 -> 0.0`).
- Parça/kapak çapraz geçişi: `180 ms`.
- Duraklatınca otomatik gizle: `auto_hide_on_pause == true` iken `5_000 ms` boyunca `0.65` opaklığa iner, ardından `300 ms` içinde kaybolur -> `visible = false`, `RedrawCadence::Idle`. `auto_hide_on_pause == false` iken duraklatılmış parçalar medya tamamen kapanana (`None`) kadar `0.65` opaklıkla görünür kalır.
- Kayan yazı (`text_width_px > slot_width_px + 1.0`): başta `2_000 ms` bekleme, `cycle = text_width_px + 48.0 * scale` boyunca `32.0 * scale px/sn` hızda sola kayma, döngü başında `1_500 ms` bekleme.
- Taşıma Modu: `visible = true`, `opacity = 1.0` zorlar; aktif medya yoksa önizleme yer tutucusu (`"rs-music-overlay"`, `"Sürükle • Kilitlemek için Esc / Sağ Tık"`) gösterir.
- Elle Gizleme: Taşıma Modu açık değilse oynatma olaylarını geçersiz kılar (`visible = false`, `Idle`).

- [ ] **Adım 1–5:** TDD testlerini yaz, fail doğrula, `src/state.rs` modülünü uygula, pass doğrula ve commit et.

---

### Görev 6: Arka Plan COM MTA Windows SMTC İşçisi (`src/smtc.rs`)

**Dosyalar:**
- Oluştur: `src/smtc.rs`
- Değiştir: `src/lib.rs` (`pub mod smtc;` ekle)

**Temel Uygulama Kuralları:**
- İşçi iş parçacığı COM'u `CoInitializeEx(None, COINIT_MULTITHREADED)` ile başlatır (RAII `ComMtaGuard` drop sırasında `CoUninitialize` çağırır).
- `GlobalSystemMediaTransportControlsSessionManager::RequestAsync()` ve tüm WinRT asenkron işlemlerini `1500 ms` zaman aşımıyla (`windows-future`) bekler; askıda kalan çağrı işçiyi kilitleyemez.
- `SessionsChanged` ve `CurrentSessionChanged` olaylarına, ayrıca oturum başına `MediaPropertiesChanged`, `PlaybackInfoChanged`, `TimelinePropertiesChanged` olaylarına abone olur; geri çağırmalar yalnızca ortak kirli bayrağını (`WakeSignal`) tetikler.
- SMTC yayınlamayan/kapatılmış oynatıcılar için WASAPI aktif ses uç noktaları + pencere başlığı yedeği (`src/fallback.rs`) ile birleştirme yapar.
- Kapak görseli çözümleme işini `(app_id, title, artist, album)` + byte hash önbelleği ile tekilleştirir; akış hatasında kapak `None` / `DEFAULT_ADAPTIVE_ACCENT` değerine düşer (ve aynı parça için geçici okuma hatasında önbellekteki kapağı korur).
- `mpsc::Sender` üzerinden anlık görüntü gönderdikten sonra `notify_hwnd != 0` ise `PostMessageW(HWND, WM_APP_MEDIA_UPDATE, 0, 0)` çağırır.

- [ ] **Adım 1–5:** WIC çözücü ve işçi yaşam döngüsü testlerini yaz, uygula, test et ve commit et.

---

### Görev 7: Yazılım Direct2D + DirectWrite + `UpdateLayeredWindow` Çizicisi (`src/render.rs`)

**Dosyalar:**
- Oluştur: `src/render.rs`
- Değiştir: `src/lib.rs` (`pub mod render;` ekle)

**Şartname Görsel Detayları:**
- `10 px` şeffaf kenar boşluğu içinde çok katmanlı yumuşak dış gölge.
- `16 px` köşe yarıçaplı koyu obsidyen yarı saydam cam kart `rgba(14, 16, 22, 0.84)`, hafif üst parlaklık gradyanı ve aktif tema vurgu rengiyle `1 px` iç çerçeve (`Adaptive`, `DarkGlass` `#E2E8F0`, `Sunset` `#FFB25B -> #C079F2`).
- `10 px` köşe yarıçaplı `56 × 56` albüm kapağı (parça geçişinde `frame.crossfade` ile yumuşak geçiş) veya `cover.is_none()` durumunda prosedürel müzik notası amblemi.
- Başlık satırı (`14.5 px` SemiBold `#F6F8FC`), sanatçı satırı + animasyonlu 3 çubuklu ekolayzer / duraklatma simgesi (`12 px` Regular `#B8C0D2`), ince ilerleme çubuğu + hizalı zaman damgaları (`10 px` `#8C96AD`).
- Taşıma Modu: kart çevresinde kesikli camgöbeği (`#38BDF8`, `2 px`) çerçeve çizer.

- [ ] **Adım 1–5:** Ekran dışı bitmap ve tema/ölçek testlerini yaz, uygula, test et ve commit et.

---

### Görev 8: Sistem Tepsisi, Kısayollar, Tıklama Geçiren Pencere ve Canlı Doğrulama (`src/tray.rs`, `src/main.rs`)

**Dosyalar:**
- Oluştur: `src/tray.rs`
- Oluştur: `src/main.rs`
- Değiştir: `src/lib.rs` (`pub mod tray;` ekle)

**Uygulama Özeti:**
- `src/tray.rs`: Bellek içinde `32 × 32` ARGB müzik simgesi (`CreateIconIndirect`), UTF-16 güvenli `set_tooltip` (`<= 127` kod birimi), ve Türkçe sağ tık menüsü (`Göster / Gizle (Ctrl+Alt+M)`, `Konumu Taşı / Kilitle (Ctrl+Alt+L)`, `Sağ Üste Sıfırla`, `Duraklatınca Gizle`, `Kaynak`, `Tema`, `Boyut`, `Çıkış`).
- `src/main.rs`:
  - Tek örnek kilidi (`Local\DenizRsMusicOverlaySingleInstance`).
  - `PerMonitorV2` DPI farkındalığı + STA COM başlatma.
  - `--help` / `-h` ve `--diagnose` / `--check` konsol komutları.
  - Tıklama geçiren en üst katman penceresi, `Ctrl+Alt+M` / `Ctrl+Alt+L` kısayolları, Taşıma Modu sürükleme/kilitleme, `2000 ms` `HWND_TOPMOST` gözcüsü, uyarlanabilir çizim zamanlayıcısı ve `WM_DISPLAYCHANGE` / `WM_DPICHANGED` tepkileri.

- [ ] **Adım 1–6:** Tepsi testlerini yaz, `src/tray.rs` ve `src/main.rs` dosyalarını uygula, `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo build --release` ve canlı sistem doğrulamasını tamamlayıp commit et.

<img width="286" height="95" alt="Ekran görüntüsü 2026-12-03 214342" src="https://github.com/user-attachments/assets/e68d608b-a4ed-4bf3-a045-9ba695d4e041" />

<img width="1919" height="1079" alt="Ekran görüntüsü 2026-12-03 214556" src="https://github.com/user-attachments/assets/b77a7d9c-d515-4c7d-889e-ef6f53980104" />

<img width="1919" height="1079" alt="Ekran görüntüsü 2026-12-03 214813" src="https://github.com/user-attachments/assets/5daa4fa1-7b50-4bcb-b8fb-c3151cf0c9ad" />

<img width="518" height="369" alt="Ekran görüntüsü 2026-12-03 215029" src="https://github.com/user-attachments/assets/3d70802c-3924-43ac-9d82-97a3e3479105" />

# 🦀 rs-music-overlay — Dokunulmaz Sağ Üst "Şu An Çalan" Katmanı

[![Rust](https://img.shields.io/badge/Dil-%25100_Saf_Rust-orange?logo=rust)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows_11_x64-0078D6?logo=windows)](https://github.com/herkunftrlx/rs-music-overlay)
[![Binary Size](https://img.shields.io/badge/Taşınabilir_EXE-~686_KB-brightgreen)](https://github.com/herkunftrlx/rs-music-overlay/releases)
[![Anti-Cheat Safe](https://img.shields.io/badge/Oyun_Enjeksiyonu-Yok_(%25100_Güvenli)-blueviolet)](#%EF%B8%8F-mimari)
[![License](https://img.shields.io/badge/Lisans-MIT-blue.svg)](LICENSE)

> **English overview:** Ultra-light (~686 KB), 100% click-through, non-focus-stealing Windows 11 Now Playing HUD written in pure Rust. Uses software Direct2D + DirectWrite + WIC over `UpdateLayeredWindow` (`ULW_ALPHA`) with native SMTC and WASAPI/window-title fallback — zero DLL/DirectX injection, anti-cheat and Instant Replay safe.

Windows 11 için saf Rust ile yazılmış, (~686 KB) ultra hafif, **%100 tıklama geçiren (*click-through*)** ve **asla odak çalmayan** sağ üst **"Şu An Çalan"** bilgi katmanı (HUD).

**Çerçevesiz Tam Ekran (Borderless Windowed) oyunlar** ve **ekran kaydı / Anında Yeniden Oynatma klipleri** (NVIDIA App Masaüstü Yakalama, OBS Ekran Yakalama) için özel olarak tasarlandı. Maç ortasında yanlışlıkla bir tıklamayı yutmadan, pencere odağını çalmadan veya oyun süreçlerine DLL enjekte etmeden aktif şarkıyı köşede şık ve temiz biçimde gösterir.

---

## ✨ Öne Çıkan Özellikler

- **👻 Gerçekten Dokunulmaz (*Tıklama Geçiren* ve Odak Korumalı):** Yerel Win32 `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` stilleri ve `WM_MOUSEACTIVATE -> MA_NOACTIVATE` işleyicisini kullanır. Fare tıklamaları ve nişan hareketleri doğrudan oyunun veya aktif pencerenin içine geçer; `Alt+Tab` listesinde ve görev çubuğunda görünmez.
- **🎥 Kayıt ve Anti-Cheat Dostu:** Sıfır DLL enjeksiyonu ve sıfır DirectX/Vulkan kancalaması (hook) — DWM `UpdateLayeredWindow` (`ULW_ALPHA`, premultiplied BGRA) ile Borderless oyunların üzerinde temizce çizilir ve NVIDIA App Anında Yeniden Oynatma / Masaüstü Yakalama kliplerinde doğrudan görünür.
- **⚡ Sıfır GPU Kuyruğu Yükü ve 144 Hz Koruması:** Yeniden kullanılabilir yukarıdan aşağıya `DIBSection` üzerinde CPU tabanlı yazılım Direct2D (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) + DirectWrite + WIC kullanır. Çoklu monitörlü (karışık yenileme hızlı) kurulumlarda DWM'nin 60 Hz'e düşmemesi için konumlandırma **yalnızca Birincil Monitör** sınırları içine sıkıca kilitlenir; uyarlanabilir çizim hızı (`0 Hz` boşta / `10 Hz` çalarken / `30 Hz` geçiş ve kayan yazıda) uygular.
- **🎵 Yerel Windows SMTC + WASAPI Ses ve Pencere Yedeği (Sıfır API Anahtarı / Sıfır Oturum):** Özel COM MTA arka plan işçisi Spotify Masaüstü, tarayıcılar (YouTube / YouTube Music), Apple Music, VLC ve yerel oynatıcılar için `GlobalSystemMediaTransportControls` dinler. Spotify'da Windows medya denetimleri (`ui.system_media_controls_enabled`) kapalı olsa bile **WASAPI aktif ses oturumları + pencere başlığı yedeği** devreye girer; canlı zaman çizelgesi kestirimi, tam Türkçe Unicode ve renkli emoji desteği, `--diagnose` tanılama çıktısı ve tek tık **"Sadece Spotify"** tepsi filtresi sunar.
- **🎨 Yayın Kalitesinde Cam Hap Tasarımı:**
  - Yumuşak dış gölgeli yarı saydam koyu cam kart, `56 × 56` yuvarlatılmış albüm kapağı (Spotify SMTC kapaklarındaki siyah çerçeveleri koyu kapaklara zarar vermeden otomatik kırpar; kare olmayan 16:9 küçük resimleri ortalayarak doldurur), animasyonlu 3 çubuklu ekolayzer, uzun başlıklar için yumuşak kayan yazı (*marquee*) ve ince ilerleme çubuğu + zaman damgaları.
  - **3 Tema:** `Kapak Rengi (Uyarlanabilir)` *(albüm kapağından okunabilir vurgu rengi çıkarır)*, `Koyu Cam` ve `Gün Batımı` (`#FFB25B` → `#C079F2`).
  - **3 Boyut Ön Ayarı:** `Küçük (0.85x)`, `Orta (1.0x)`, `Büyük (1.2x)`.
  - **Duraklatınca Otomatik Gizle:** Müzik duraklatıldığında 5 saniye boyunca hafifçe soluklaşır, ardından pürüzsüzce kaybolur ve oynatma devam edene kadar `0 Hz` uyku moduna geçer.
- **📦 Tek Taşınabilir Uygulama:** ~686 KB tek başına çalışan `.exe`, kurulum gerektirmez, ayarları yanındaki `MusicOverlayConfig.json` dosyasına atomik olarak yazar, tek örnek kilidi (*single-instance mutex*) kullanır ve başlangıç kayıt defterini şişirmez.

---

## 🎮 Kontroller ve Kısayollar

| Kontrol | İşlem |
|---|---|
| **`Ctrl + Alt + M`** | Katman görünürlüğünü aç / kapat (Göster / Gizle) |
| **`Ctrl + Alt + L`** | **Taşıma Modu**nu aç / kilitle (kartı Birincil Monitör içinde sürüklemeyi açar; tekrar kilitlemek için `Esc`, kart üzerinde sağ tık veya yeniden `Ctrl + Alt + L` tuşlarına basabilirsiniz) |
| **Sistem Tepsisi Sol Çift Tık** | Katman görünürlüğünü aç / kapat |
| **Sistem Tepsisi Sağ Tık** | Hızlı menüyü aç: Göster/Gizle, Konumu Taşı/Kilitle, Sağ Üste Sıfırla, Duraklatınca Gizle, Kaynak (`Tüm Medyalar` / `Sadece Spotify`), Tema (`Kapak Rengi (Uyarlanabilir)` / `Koyu Cam` / `Gün Batımı`), Boyut (`Küçük` / `Orta` / `Büyük`), Çıkış |

---

## 🏗️ Mimari

```
Arka Plan İşçisi (COM MTA)                 Ana Arayüz İş Parçacığı (Win32 STA)
──────────────────────────                 ──────────────────────────────────
GlobalSystemMediaTransportControls  mpsc   Tıklama Geçiren Topmost HWND
 + WinRT Olay Abonelikleri         ──────► OverlayStateMachine (solma/kayma/marquee)
 + WASAPI + Pencere Başlığı Yedeği WM_APP  Yazılım Direct2D + DirectWrite + WIC
 + WIC Kapak Çözme & Kırpma                -> IWICBitmap (32bppPBGRA)
 + Baskın Vurgu Rengi Çıkarımı             -> Yukarıdan Aşağı DIBSection
 + Hash Önbelleği                          -> UpdateLayeredWindow (ULW_ALPHA)
```

---

## 🚀 Hızlı Başlangıç

### Seçenek 1: Taşınabilir İkili (Portable)
[**Releases**](https://github.com/herkunftrlx/rs-music-overlay/releases) sayfasından güncel `rs-music-overlay.exe` (veya `rs-music-overlay-windows-x64.zip`) dosyasını indirin ve çift tıklayarak çalıştırın.

### Seçenek 2: Kaynak Koddan Derleme
Rust (`edition = "2024"`, Windows 10/11 x64) gerektirir:

```powershell
cargo test
cargo build --release
```

Tek başına çalışabilen taşınabilir ikili dosya `target\release\rs-music-overlay.exe` konumuna üretilir.

### Sorun Giderme ve Tanılama
Hangi medya oturumlarının, aktif WASAPI ses akışlarının ve pencere yedeklerinin algılandığını görmek için:

```powershell
.\rs-music-overlay.exe --diagnose
```

---

## 🔐 Doğrulama (SHA-256 ve Derleme Kanıtı)

Her resmi Windows sürüm ikilisi, doğrudan bu deponun kaynak kodundan GitHub Actions (`windows-latest`) üzerinde derlenir; `SHA256SUMS.txt` dosyası ve kriptografik **GitHub Build Provenance Attestation** ile yayımlanır. İndirdiğiniz dosyanın orijinalliğini ve bütünlüğünü kolayca doğrulayabilirsiniz:

```powershell
# SHA256SUMS.txt veya GitHub Release tablosundaki değerle karşılaştırın
Get-FileHash .\rs-music-overlay.exe -Algorithm SHA256

# İsteğe bağlı: İkili dosyanın bu GitHub deposundan derlendiğini kriptografik olarak doğrulayın
gh attestation verify .\rs-music-overlay.exe --repo herkunftrlx/rs-music-overlay
```

---

*Deniz (**`@herkunftrlx`**) tarafından 🦀 Rust ile geliştirildi*

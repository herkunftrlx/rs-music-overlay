# Tasarım Dokümanı — `rs-music-overlay` (Dokunulmaz "Şu An Çalan" Katmanı)

**Tarih:** 2026-11-20  
**Yazar:** Antigravity (Deniz için)  
**İnceleme Durumu:** Onaylandı — 2026-11-20  
**Proje Türü:** Tek başına masaüstü yardımcı aracı  
**Depo Yolu:** `rs-music-overlay`

---

## 1. Amaç ve Gerekçe

Deniz, ekranın **sağ üst köşesine** sabitlenmiş, tamamen **dokunulmaz** (*tıklama geçiren / click-through* ve *odak çalmayan*) kompakt, canlı bir "Şu An Çalan" müzik bilgi kartı (HUD) istemektedir.

Bu ihtiyacın arkasında iki temel sorun vardır:
1. **Oyun güvenliği:** Standart masaüstü mini oynatıcıları yanlışlıkla tıklamaları yutar, pencere odağını çalar veya maç ortasında (ör. Rocket League) nişanı/kontrolü bozar. Windows'un yerleşik ses/medya açılır penceresi ise birkaç saniye içinde kaybolur.
2. **Ekran kaydı netliği:** NVIDIA App Anında Yeniden Oynatma (15 sn klipler, 1080p 60 FPS AV1) ile klip alırken sağ üst köşede oynatma süresince sabit duran temiz bir şarkı kartı, Rocket League'in sağ alt köşedeki kendi müzik bildirimiyle çakışmadan arka plan müziğini otomatik olarak gösterir.

---

## 2. Hedefler, Hedef Dışı Konular ve Anti-Hedefler

### Hedefler
- Birincil monitörün sağ üst köşesinde her zaman en üstte duran, **%100 tıklama geçiren** ve **asla odak çalmayan** katman penceresi.
- Windows SMTC (`GlobalSystemMediaTransportControls`) üzerinden **sıfır API anahtarı ve sıfır OAuth girişi** ile aktif medyayı (parça adı, sanatçı, albüm kapağı, çalma durumu, ilerleme) yerel olarak gösterir (SMTC kapalı durumlar için WASAPI + pencere başlığı yedeğiyle desteklenir).
- **Borderless Windowed (Çerçevesiz Pencereli)** oyunların üzerinde **Masaüstü Yakalama AÇIK** durumdaki **NVIDIA App** Anında Yeniden Oynatma / Kayıt çıktılarında güvenilir şekilde görünür.
- İdiomatik Rust (`edition = "2024"`) ile yazılmış, harici çalışma zamanı bağımlılığı olmayan, oyun süreçlerine enjeksiyon yapmayan (anti-cheat dostu), boşta neredeyse sıfır CPU ve sıfır GPU kuyruğu yükü bindiren tek bir ultra hafif **taşınabilir `.exe`**.
- Dokunulmaz pencerenin kullanıcıyı asla kilitlememesi için temiz çıkış/kontrol yolları (sistem tepsisi + genel kısayollar + geçici Taşıma Modu).

### Hedef Dışı Konular
- **Katmanın üzerinde doğrudan oynatma düğmeleri yok** (tıklanabilir oynat/duraklat/atla düğmeleri bulunmaz — normal kullanımda katman tamamen dokunulmaz kalmalıdır).
- **DirectX/Vulkan DLL enjeksiyonu veya oyun süreci kancalaması yok** (Borderless + Masaüstü Yakalama ile gereksizdir ve anti-cheat açısından risklidir).
- İlk sürümde eşzamanlı şarkı sözleri, ses spektrumu görselleştirici veya Spotify Web API OAuth entegrasyonu yok.
- **Varsayılan olarak kurulum sihirbazı, Windows servisi veya otomatik başlangıç kayıt defteri değişikliği yok** (taşınabilir ZIP / tek `.exe` yaklaşımı).

### Anti-Hedefler (Teknik olarak çalışsa bile başarısızlık sayılacak durumlar)
- Rocket League oynarken veya masaüstü uygulamalarını kullanırken pencere odağını çalmak ya da tek bir fare tıklamasını / üzerine gelme olayını bile yutmak.
- İkincil monitöre (`\\.\DISPLAY2`) taşarak veya sınırı aşarak DWM'nin birincil monitörü **144 Hz'den 60 Hz'e** düşürmesine yol açmak.
- Türkçe karakterleri (`ğ, ş, ı, İ, ö, ü, ç, â`) bozuk çizmek ya da Spotify SMTC albüm kapaklarının etrafındaki siyah letterbox çerçevelerini olduğu gibi bırakmak.
- Sabit/duraklatılmış durumdayken fark edilir CPU/GPU tüketmek ya da uzun oyun oturumları boyunca GDI/COM/WIC tanıtıcısı (handle) sızdırmak.
- `Alt+Tab` listesinde veya görev çubuğunda görünmek ya da kullanıcıya taşıma, gizleme veya kapatma yolu bırakmamak.

---

## 3. Doğrulanmış Hedef Ortam ve Kısıtlar

Hedef Windows 11 sisteminde gözlemlenen teknik ortam ve kısıtlar:
- **İşletim Sistemi:** Microsoft Windows 11 Home 26H2 (`10.0.26300`, Derleme `26300`).
- **Ekranlar:**
  - Birincil `\\.\DISPLAY1`: `1920 × 1080`, `144 Hz`, `96 DPI` (%100 ölçekleme), `WorkingArea = 1920 × 1048`.
  - İkincil `\\.\DISPLAY2`: `1440 × 900`, **solda** konumlandırılmış (`X = -1440, Y = 54`).
  - **Sert kısıt:** Katman penceresi mutlaka Birincil Monitör sınırları (`0..1920, 0..1080`) içinde kalmalıdır; aksi hâlde DWM yenileme hızını ikincil monitörün hızına düşürebilir (`snow-overlay` deneyiminden doğrulanan ders).
- **GPU ve DWM:**
  - `NVIDIA GeForce RTX 4050 Laptop GPU` (ve tümleşik AMD Radeon Graphics).
  - `HKLM\SOFTWARE\Microsoft\Windows\Dwm\OverlayTestMode = 5` (MPO devre dışı — yarı saydam katmanlı pencereler Windows 11 MPO titremesini tetiklemez).
  - `HwSchMode = 2` (HAGS etkin), `VRROptimizeEnable = 1`.
- **Oyun ve Yakalama:**
  - Rocket League **Sınırsız (Borderless Windowed)** modunda `1920 × 1080`, `240 FPS` sınırıyla çalışır ve kendi müzik bildirimini **sağ alt** köşede gösterir.
  - **NVIDIA App** Anında Yeniden Oynatma (`15 sn`, `1080p 60 FPS`, `AV1`, `12 Mbps`) ve **Masaüstü Yakalama = AÇIK**.
- **Müzik Ortamı:**
  - Spotify Masaüstü (`%APPDATA%\Spotify\Spotify.exe`), Windows SMTC üzerinden (`SourceAppUserModelId = "Spotify.exe"`) `Title`, `Artist`, `AlbumTitle`, `Thumbnail`, `Position`, `EndTime` ve `LastUpdatedTime` alanlarını yayınlar (zaman bilgisi birkaç saniyede bir güncellendiğinden aralarda istemci tarafı kestirim gerekir; SMTC tercihi kapalıysa WASAPI + pencere yedeği devreye girer).
- **Araç Zinciri ve Standartlar:**
  - Saf idiyomatik Rust (`edition = "2024"`), C/C++ kodu yok, taşınabilir yapılandırma dosyası `.exe` ile aynı klasörde saklanır.

---

## 4. Değerlendirilen ve Seçilen Yaklaşımlar

### Baştan Elenenler
- **Python:** CPython çalışma zamanı + GIL + WinRT/GUI sarmalayıcıları 240 FPS oyun sırasında gereksiz bellek/GC tüketir; tek dosya paketleme (PyInstaller) büyük ve AV/anti-cheat şüphesine açık ikililer üretir.
- **WebView2 / Electron / Tauri:** Tek bir 320×76 kart için Chromium/WebView2 alt süreçleri ayağa kaldırmak bellek israfıdır ve hafif taşınabilir araç hedefine aykırıdır.

### Karşılaştırılan Yaklaşımlar
1. **Saf Rust + `windows` crate (`0.62.x`) + `UpdateLayeredWindow` *(Seçilen Yaklaşım)***
   - *Nasıl:* Arka planda MTA iş parçacığında olay güdümlü WinRT SMTC; CPU tabanlı yazılım Direct2D (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) + DirectWrite + WIC ile `IWICBitmap` üzerine premultiplied ARGB çizim, yeniden kullanılabilir yukarıdan aşağıya `CreateDIBSection` içine kopyalama ve `UpdateLayeredWindow(ULW_ALPHA, AC_SRC_ALPHA)` ile sunum.
   - *Artılar/Eksiler:* Sıfır GC, Rocket League ile sıfır GPU kuyruğu çekişmesi, NVIDIA Masaüstü Yakalama ile tam uyumluluk, harici font/görsel kütüphanesi gerektirmeden yerel Türkçe/Emoji DirectWrite tipografisi ve WIC görsel çözme, çok küçük tek `.exe`. XAML/CSS'ye kıyasla biraz daha manuel yerleşim kodu gerektirir ancak tek bir kart için son derece yönetilebilirdir.
2. **Saf Rust + GPU `Direct2D` / `DirectComposition`**
   - *Artılar/Eksiler:* Donanım hızlandırmalı animasyon sağlar ancak `DirectComposition` swapchain ömrü + `WS_EX_TRANSPARENT` + NVIDIA Masaüstü Yakalama karmaşıklık ekler ve küçük bir durum kartı için GPU kuyruğunu gereksiz meşgul eder.
3. **C# (.NET WPF) + Yerel WinRT**
   - *Artılar/Eksiler:* Hızlı XAML tasarımı sunar fakat `.NET SDK` sistemde kurulu değildir, CLR/GC/WPF çalışma zamanı yükü getirir ve tek dosya çıktı çok büyür.

---

## 5. Ürün ve Arayüz (UX) Şartnamesi

### Temel Tasarım Kararları
- Ekranın sağ üst konumu (Rocket League'in sağ alt bildiriminden uzak).
- Dokunulmaz (*tıklama geçiren*, odak çalmayan, aktif oyunu/uygulamayı asla sabote etmeyen).
- Çalan müziği canlı gösterir ve NVIDIA Masaüstü Yakalama kliplerinde temizce çıkar.
- Yaklaşım 1 (Saf Rust + `windows` crate + `UpdateLayeredWindow`) ile geliştirilir.

### Onaylanmış Tasarım Ayrıntıları

#### 5.1 Görsel Kart Tasarımı ("Yayın Kalitesinde Cam Hap")
- **Boyutlar (`Orta` = `1.0x` ölçek):**
  - Görsel kart: **320 × 76 px**, yuvarlatılmış köşeler (`16 px` yarıçap).
  - Katmanlı pencere tamponu, yumuşak dış gölge için tüm kenarlarda `10 px` şeffaf boşluk içerir -> **340 × 96 px** pencere bitmap'i.
  - Sistem tepsisi menüsünden seçilebilen ölçekler: **Küçük (`0.85x`)**, **Orta (`1.0x`, varsayılan)**, **Büyük (`1.2x`)**.
  - Varsayılan çapa: Birincil monitörün (`\\.\DISPLAY1`) sağ üst köşesi, üst ve sağ kenardan **20 px** görsel boşluk.
- **Yüzey ve Okunabilirlik (hem parlak oyun sahneleri hem koyu menüler üzerinde 1080p 12 Mbps AV1 kayıt için ayarlı):**
  - Koyu obsidyen yarı saydam cam dolgu (`rgba(14, 16, 22, 0.84)`), üst kenarda hafif parlaklık gradyanı, yumuşak dış gölge ve aktif temanın vurgu rengiyle renklendirilmiş net `1 px` iç çerçeve.
- **Kart İçi Yerleşim:**
  - **Sol:** `56 × 56 px` albüm kapağı, kartın sol/üst/alt kenarından `10 px` içeride, `10 px` köşe yarıçaplı çerçeveye kırpılmış ve `1 px` ince iç kenarlıklı.
    - *Spotify SMTC kenarlık düzeltmesi:* Simetrik kenar taramasıyla koyu albüm kapaklarını bozmadan Spotify'ın 300×300 kapaklardaki 33 px siyah çerçevesini otomatik tespit edip kırpar; ardından yüksek kalitede (`WICBitmapInterpolationModeFant` / Direct2D) 56×56 boyutuna ölçekler.
    - *Kapaksız durum yedeği:* Aktif vurgu rengiyle çizilmiş sade, minimalist müzik notası amblemi gösterir.
  - **Sağ metin yığını** (kartın solundan `78 px` içeride başlar, `14 px` sağ boşluk -> `1.0x` ölçekte `228 px` metin genişliği):
    - **Satır 1 — Parça Adı:** `Segoe UI Variable Display` (yedek `Segoe UI`), SemiBold, `14.5 px`, `#F6F8FC`; renkli emoji ve tam Türkçe Unicode için `D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT` etkindir. Tek satırdır; genişlik alanı aşarsa `2.0 sn` bekler, sol/sağ yumuşak opaklık maskesi ve `48 px` boşluk ile `32 px/sn` hızında sola kayar (*marquee*), başa döndüğünde `1.5 sn` bekler.
    - **Satır 2 — Sanatçı ve Durum:** `Segoe UI Variable Text` (yedek `Segoe UI`), Regular, `12 px`, `#B8C0D2`, sığmazsa üç nokta ile kısaltılır. Sağda `Playing` durumunda animasyonlu 3 çubuklu mini ekolayzer, `Paused` durumunda duraklatma simgesi (`❚❚`) yer alır.
    - **Satır 3 — İlerleme Çubuğu ve Zaman Damgaları:** İnce `3 px` yuvarlatılmış iz (`rgba(255,255,255,0.14)`), vurgu dolgusu + önde hafif parlama, yanında `10 px` hizalı zaman damgaları (sol `1:24` / sağ `4:57`, `#8C96AD`). `EndTime == 0` (canlı yayın / radyo / bilinmeyen süre) ise ilerleme satırı temizce gizlenir ve Parça Adı + Sanatçı dikey olarak ortalanır.
- **Temalar:**
  - **`Kapak Rengi (Uyarlanabilir)` *(varsayılan)*:** Albüm kapağından canlı ve okunaklı baskın bir vurgu rengi çıkarır (siyaha/beyaza çok yakın pikselleri yok sayar, HSL doygunluk/parlaklık değerlerini koyu cam üzerinde okunabilir bir banda sıkıştırır); kapak yoksa buz mavisi-mor tona döner.
  - **`Koyu Cam`:** Gümüş-beyaz vurgulu (`#E2E8F0`) sade koyu obsidyen görünüm.
  - **`Gün Batımı` (`Sunset`):** `#FFB25B -> #C079F2` renk geçişli imza vurgu teması.

#### 5.2 Hareket, Otomatik Gizleme ve Güç Disiplini
- **Parça Değişimi / Görünme Geçişi:** Ekrana girerken sağdan `8 px` yatay kayma ile `220 ms` kübik ease-out belirme; görünürken parça/kapak değiştiğinde `180 ms` çapraz geçiş (crossfade).
- **Duraklatınca Otomatik Gizle (varsayılan AÇIK, sistem tepsisinden değiştirilebilir):**
  - Oynatma `Paused` veya `Stopped` durumuna geçtiğinde (ya da tüm oturumlar kapandığında) kart `5 saniye` boyunca `0.65` opaklığa iner, ardından `300 ms` içinde soluklaşarak gizlenir (`SW_HIDE`); böylece duraklatılmış müzik kliplerde yer kaplamaz.
  - Oynatma tekrar başladığında (`Playing`) yumuşak bir kayma ile geri görünür (`SW_SHOWNOACTIVATE`).
  - Kullanıcı "Duraklatınca Gizle" seçeneğini kapatırsa, duraklatılmış parçalar tüm medya oturumları kapanana dek (hafif soluk biçimde) ekranda kalır.
- **Uyarlanabilir Yenileme Hızı (%0 Boşta CPU):**
  - **Gizli / Sabit Duraklatılmış:** Olay güdümlü bekleme (`GetMessageW`, zamanlayıcı yok) -> **saniyede 0 çizim**.
  - **Kayan yazı/geçiş olmadan çalarken:** Hafif ekolayzer ve ilerleme çubuğu için **10 fps**.
  - **Aktif geçiş veya kayan yazı sırasında:** **30 fps**.

#### 5.3 Medya Kaynağı Seçimi ve Zaman Kestirimi
- **Kaynak Modu:**
  - **`Tüm Medyalar` (varsayılan):** Tüm Windows SMTC kaynaklarını (Spotify Masaüstü, Chrome/Edge/Brave YouTube & YouTube Music, Apple Music, VLC vb.) ve desteklenen pencere/WASAPI yedeklerini izler.
  - **`Sadece Spotify` (tepsi seçeneği):** Yalnızca `app_id` değeri `"spotify"` içeren oturumları gösterir.
- **Çoklu Oturum Önceliği:**
  1. Uygun oturumlar arasında `PlaybackStatus::Playing` olan varsa onu seç (aktif ses çıkışı + SMTC `GetCurrentSession()` + zaman güncelliği önceliğiyle).
  2. Yoksa az önce çalan ve şimdi `Paused` olan uygun oturumu bekleme/otomatik gizleme süresi boyunca koru.
  3. Aksi hâlde `NoMedia` kabul et.
- **Zaman Çizelgesi Kestirimi:**
  - `Playing` iken `effective_pos = clamp(position + (now_utc - last_updated_time) * playback_rate, start_time, end_time)` formülüyle hesaplanır; `Paused` iken `position` değerinde dondurulur.

#### 5.4 Dokunulmazlık, Tepsi Menüsü ve Kısayollar
- **Pencere Stilleri:** `WS_POPUP`, genişletilmiş stiller `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`.
- **En Üstte Kalma Koruması:** Katman görünürken periyodik olarak (~2 sn) ve ekran/sıra olaylarında `SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` çağrılır; asla `SetForegroundWindow` veya `SW_SHOW` çağrılmaz.
- **Sistem Tepsisi (`Shell_NotifyIconW`):**
  - Bellekte prosedürel olarak üretilen keskin `HICON` (harici ikon dosyası gerektirmez).
  - İpucu (tooltip) metni uygulama adı ve çalan parçayı gösterir (`rs-music-overlay — Sanatçı - Parça`).
  - Tepsi simgesine sol çift tık: manuel görünürlüğü aç/kapat.
  - Sağ tık bağlam menüsü (Türkçe):
    - `Göster / Gizle (Ctrl+Alt+M)`
    - `Konumu Taşı / Kilitle (Ctrl+Alt+L)` *(kilit açıkken işaretli)*
    - `Sağ Üste Sıfırla`
    - *(ayırıcı)*
    - `Duraklatınca Gizle` *(onay kutusu, varsayılan AÇIK)*
    - `Kaynak` alt menüsü -> `Tüm Medyalar` *(varsayılan)* / `Sadece Spotify`
    - `Tema` alt menüsü -> `Kapak Rengi (Uyarlanabilir)` *(varsayılan)* / `Koyu Cam` / `Gün Batımı`
    - `Boyut` alt menüsü -> `Küçük` / `Orta` *(varsayılan)* / `Büyük`
    - *(ayırıcı)*
    - `Çıkış`
- **Taşıma Modu (Güvenli Yeniden Konumlandırma):**
  - Tepsi menüsünden veya `Ctrl+Alt+L` ile açılır.
  - Geçici olarak `WS_EX_TRANSPARENT` stilini kaldırır, müzik çalmasa bile kartı (önizleme metniyle) gösterir, etrafına kesikli camgöbeği (`#38BDF8`) çerçeve çizer ve sol fare tuşuyla sürüklemeye izin verir.
  - Sürükleme koordinatları **sıkı biçimde Birincil Monitör sınırları içinde tutulur** (`MonitorFromPoint((0,0), MONITOR_DEFAULTTOPRIMARY)`).
  - Kilitlendiğinde (`Ctrl+Alt+L`, `Esc`, kart üzerine sağ tık veya tepsiden `Kilitle`) `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` geri uygulanır ve `(margin_right, margin_top)` değerleri `MusicOverlayConfig.json` dosyasına kaydedilir.
- **Genel Kısayollar** (`RegisterHotKey`, başka uygulama almışsa hata vermeden devam eder):
  - `Ctrl + Alt + M`: Elle Gizle / Göster.
  - `Ctrl + Alt + L`: Taşıma Modunu aç / kapat.
- **Tek Örnek Koruması:** Adlandırılmış Win32 mutex (`Local\DenizRsMusicOverlaySingleInstance`); ikinci başlatma sessizce `0` koduyla çıkar.

---

## 6. Sistem Mimarisi ve Eşzamanlılık Modeli

- **COM Apartment Ayrımı:** Win32 arayüz ve sistem tepsisi STA (`COINIT_APARTMENTTHREADED`) üzerinde; WinRT SMTC, WASAPI ses denetimi ve WIC kapak çözümleme ise ayrı bir MTA iş parçacığı (`COINIT_MULTITHREADED`) üzerinde çalışır ve `std::sync::mpsc` + `PostMessageW(hwnd, WM_APP_MEDIA_UPDATE, 0, 0)` ile haberleşir.
- **Kapak Tekilleştirme Önbelleği:** Son `(source_app, title, artist, album, thumbnail_byte_hash)` önbellekte tutulur.
- **Sıfır Tanıtıcı Sızıntısı:** Pencere boyutu başına tek `IWICBitmap`, `ID2D1RenderTarget`, `HDC`, `HBITMAP` RAII yapılarıyla yönetilir ve deterministik `Drop` ile serbest bırakılır.
- **Atomik Yapılandırma Kaydı:** `.exe` yanındaki `MusicOverlayConfig.json`, geçici dosya + değiştirme yöntemiyle atomik yazılır; dosya eksik veya bozuksa güvenle varsayılanlara döner.
- **Ekran Değişikliği Güvenliği:** `WM_DISPLAYCHANGE` ve `WM_DPICHANGED` mesajlarında Birincil Monitör `RECT` alanı yeniden sorgulanır ve konum sınırlar içine çekilir.

---

## 7. Doğrulama ve Test Stratejisi

Oturum seçimi, zaman çizelgesi matematiği, albüm kapağı kenarlık kırpma ve vurgu rengi çıkarımı, animasyon/kayan yazı/otomatik gizleme durum makinesi, birincil monitör sınırlandırması, yapılandırma kalıcılığı ve pencere/WASAPI yedek algılamasını kapsayan TDD birim testleri (`cargo test`); ardından `cargo clippy --all-targets -- -D warnings`, `cargo build --release` ve gerçek Spotify / oyun ortamında canlı doğrulama.

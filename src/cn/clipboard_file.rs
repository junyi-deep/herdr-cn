//! A local copy for an explicit terminal paste. This module never reads
//! the clipboard, sends input, or removes user-selected files.
use gpui::ImageFormat;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const SAVED_LIMIT: usize = 10 * 1024 * 1024;
const RAW_LIMIT: usize = 64 * 1024 * 1024;
const RETAIN: Duration = Duration::from_secs(7 * 24 * 3600);
const INVALID: &str = "剪贴板图片损坏或格式不支持 / Invalid or unsupported clipboard image";
const LARGE: &str = "图片过大，请缩小后粘贴 / Image too large. Paste a smaller image.";
const SAVE: &str = "无法安全保存剪贴板图片 / Cannot safely save the clipboard image";

// Windows CF_DIB and macOS TIFF can be much larger than the PNG they
// produce. Bound both the decoded image and the encoded output.
#[derive(Default)]
struct Png(Vec<u8>);
impl Write for Png {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > SAVED_LIMIT - self.0.len() {
            return Err(io::Error::other(LARGE));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn stage(dir: &Path, format: ImageFormat, bytes: &[u8]) -> Result<PathBuf, String> {
    use image::ImageFormat as F;
    let source = match format {
        ImageFormat::Png => F::Png,
        ImageFormat::Jpeg => F::Jpeg,
        ImageFormat::Gif => F::Gif,
        ImageFormat::Webp => F::WebP,
        ImageFormat::Bmp => F::Bmp,
        ImageFormat::Tiff => F::Tiff,
        _ => return Err(INVALID.into()),
    };
    let convert = matches!(source, F::Bmp | F::Tiff);
    if bytes.len() > if convert { RAW_LIMIT } else { SAVED_LIMIT } {
        return Err(LARGE.into());
    }
    if image::guess_format(bytes).ok() != Some(source) {
        return Err(INVALID.into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), source);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| match e {
        image::ImageError::Limits(_) => LARGE,
        _ => INVALID,
    })?;
    let mut png = Png::default();
    let (ext, content) = if convert {
        image
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .map_err(|_| LARGE)?;
        ("png", png.0.as_slice())
    } else {
        (format.extension(), bytes)
    };
    drop(image);
    let _guard = private_directory(dir).map_err(|_| SAVE)?;
    let path = dir.join(format!("paste-{}.{ext}", Uuid::new_v4().simple()));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.access_mode(0x4004_0000).share_mode(0); // GENERIC_WRITE | WRITE_DAC
    }
    let mut file = options.open(&path).map_err(|_| SAVE)?;
    let write = (|| {
        #[cfg(windows)]
        super::ordinary_store::restrict(&file)?;
        file.write_all(content)
    })();
    drop(file);
    if write.is_err() {
        let _ = fs::remove_file(&path);
        return Err(SAVE.into());
    }
    expire(dir);
    Ok(path)
}

fn private_directory(dir: &Path) -> io::Result<File> {
    if !dir.is_absolute()
        || !dir
            .to_str()
            .is_some_and(|p| !p.chars().any(char::is_control))
    {
        return Err(io::Error::other(SAVE));
    }
    let mut create = fs::DirBuilder::new();
    let mut open = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        create.mode(0o700);
        open.read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // WRITE_DAC | FILE_READ_ATTRIBUTES. Open the directory itself, never
        // a junction target. Hold it without delete sharing until done.
        open.access_mode(0x0004_0080)
            .share_mode(3)
            .custom_flags(0x0220_0000);
    }
    if let Err(error) = create.create(dir)
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error);
    }
    let handle = open.open(dir)?;
    let meta = handle.metadata()?;
    if !meta.is_dir() || !safe(&meta) {
        return Err(io::Error::other(SAVE));
    }
    #[cfg(windows)]
    super::ordinary_store::restrict(&handle)?;
    Ok(handle)
}

fn safe(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid takes no arguments and observes the current process.
        meta.uid() == unsafe { libc::geteuid() }
            && meta.mode() & 0o077 == 0
            && (meta.is_dir() || meta.nlink() == 1)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 == 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
}

// Only on another successful paste, and never recurse. A draft can outlive
// a window, or be read by the CLI well after the user pressed Paste.
fn expire(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(id) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("paste-"))
        else {
            continue;
        };
        if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("png" | "jpg" | "gif" | "webp")
        ) && Uuid::parse_str(id)
            .is_ok_and(|u| u.get_version_num() == 4 && u.simple().to_string() == id)
            && let Ok(meta) = entry.metadata()
            && meta.is_file()
            && safe(&meta)
            && meta
                .modified()
                .is_ok_and(|m| m.elapsed().is_ok_and(|age| age >= RETAIN))
        {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat as F};

    struct Cache(PathBuf);
    impl Cache {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("paste-test-{}", Uuid::new_v4())))
        }
    }
    impl Drop for Cache {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn encode(format: F, width: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(width, 1)
            .write_to(&mut out, format)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn validates_supported_rasters_and_converts_tiff_to_png() {
        let cache = Cache::new();
        for (format, source, ext) in [
            (ImageFormat::Png, F::Png, "png"),
            (ImageFormat::Jpeg, F::Jpeg, "jpg"),
            (ImageFormat::Gif, F::Gif, "gif"),
            (ImageFormat::Webp, F::WebP, "webp"),
            (ImageFormat::Tiff, F::Tiff, "png"),
        ] {
            let bytes = encode(source, 2);
            let path = stage(&cache.0, format, &bytes).unwrap();
            assert_eq!(path.extension().unwrap(), ext);
            assert_eq!(image::image_dimensions(&path).unwrap(), (2, 1));
            if source != F::Tiff {
                assert_eq!(fs::read(&path).unwrap(), bytes);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    cache.0.metadata().unwrap().permissions().mode() & 0o777,
                    0o700
                );
                assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            }
        }
    }

    #[test]
    fn windows_clipboard_dib_under_the_gpui_bmp_header() {
        let cache = Cache::new();
        // GPUI prepends a 14-byte BMP header. Exercise BGR row padding,
        // top-down BGRX and the optional BI_BITFIELDS masks.
        for (bits, height, compression) in [(24u16, 1i32, 0u32), (32, -1, 0), (32, 1, 3)] {
            let offset = if compression == 3 { 66u32 } else { 54 };
            let mut bmp = vec![0; offset as usize];
            bmp[..2].copy_from_slice(b"BM");
            bmp[2..6].copy_from_slice(&(offset + 4).to_le_bytes());
            bmp[10..14].copy_from_slice(&offset.to_le_bytes());
            bmp[14] = 40;
            bmp[18] = 1;
            bmp[22..26].copy_from_slice(&height.to_le_bytes());
            bmp[26] = 1;
            bmp[28..30].copy_from_slice(&bits.to_le_bytes());
            bmp[30..34].copy_from_slice(&compression.to_le_bytes());
            bmp[34] = 4;
            if compression == 3 {
                bmp[56] = 255;
                bmp[59] = 255;
                bmp[62] = 255;
            }
            bmp.extend_from_slice(&[30, 20, 10, 0]);
            let path = stage(&cache.0, ImageFormat::Bmp, &bmp).unwrap();
            assert_eq!(path.extension().unwrap(), "png");
            assert_eq!(image::open(path).unwrap().to_rgb8().as_raw(), &[10, 20, 30]);
        }
    }

    #[test]
    fn rejects_broken_mislabeled_or_oversized_images_before_creating_files() {
        let cache = Cache::new();
        for (kind, data) in [
            (ImageFormat::Svg, b"<svg/>".to_vec()),
            (ImageFormat::Jpeg, encode(F::Png, 1)),
            (ImageFormat::Png, encode(F::Png, 1)[..20].to_vec()),
            (ImageFormat::Png, encode(F::Png, 8193)),
            (ImageFormat::Bmp, b"BM".to_vec()),
            (ImageFormat::Png, vec![0; SAVED_LIMIT + 1]),
        ] {
            let error = stage(&cache.0, kind, &data).unwrap_err();
            assert!(matches!(error.as_str(), INVALID | LARGE));
        }
        assert!(!cache.0.exists());
        let mut output = Png(vec![0; SAVED_LIMIT]);
        assert!(output.write_all(&[0]).is_err());
    }

    #[test]
    fn expires_only_old_cache_copies_without_replacing_pending_pastes() {
        let cache = Cache::new();
        let paste = || stage(&cache.0, ImageFormat::Png, &encode(F::Png, 1)).unwrap();
        let first = paste();
        let pending = paste();
        let user = cache.0.join("paste-personal.png");
        fs::write(&user, b"keep").unwrap();
        for path in [&first, &user] {
            OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - RETAIN - Duration::from_secs(1))
                .unwrap();
        }
        #[cfg(unix)]
        let link = {
            let link = cache
                .0
                .join(format!("paste-{}.png", Uuid::new_v4().simple()));
            std::os::unix::fs::symlink(&user, &link).unwrap();
            link
        };
        let next = paste();
        assert_ne!(pending, next);
        assert!(pending.is_file() && next.is_file() && !first.exists());
        assert_eq!(fs::read(user).unwrap(), b"keep");
        #[cfg(unix)]
        assert!(link.is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_or_public_cache_directories() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let cache = Cache::new();
        fs::create_dir(&cache.0).unwrap();
        let link = cache.0.join("alias");
        symlink(&cache.0, &link).unwrap();
        fs::set_permissions(&cache.0, fs::Permissions::from_mode(0o700)).unwrap();
        let bytes = encode(F::Png, 1);
        assert!(stage(&link, ImageFormat::Png, &bytes).is_err());
        fs::set_permissions(&cache.0, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(stage(&cache.0, ImageFormat::Png, &bytes).is_err());
        assert_eq!(fs::read_dir(&cache.0).unwrap().count(), 1);
    }
}

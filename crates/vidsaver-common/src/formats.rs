use std::path::Path;

/// Supported media formats with detection via file extension and magic bytes.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use vidsaver_common::MediaFormat;
///
/// let fmt = MediaFormat::detect_from_extension(Path::new("video.mp4"));
/// assert_eq!(fmt, Some(MediaFormat::Mp4));
/// assert!(fmt.unwrap().is_video());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaFormat {
    // Image formats
    /// JPEG image.
    Jpeg,
    /// HEIF/HEIC image.
    Heif,
    /// GIF image (possibly animated).
    Gif,
    /// PNG image.
    Png,
    /// BMP bitmap image.
    Bmp,
    /// WebP image.
    Webp,

    // Video formats
    /// Matroska video container.
    Mkv,
    /// MPEG-4 Part 14 container.
    Mp4,
    /// Audio Video Interleave container.
    Avi,
    /// `WebM` video container.
    Webm,
    /// Flash Video container.
    Flv,
    /// `QuickTime` movie container.
    Mov,
    /// Windows Media Video.
    Wmv,
    /// MPEG transport stream.
    Ts,
    /// MPEG-4 video (iTunes).
    M4v,
}

impl MediaFormat {
    /// Returns `true` if this format is a video container.
    pub fn is_video(&self) -> bool {
        matches!(
            self,
            Self::Mkv
                | Self::Mp4
                | Self::Avi
                | Self::Webm
                | Self::Flv
                | Self::Mov
                | Self::Wmv
                | Self::Ts
                | Self::M4v
        )
    }

    /// Returns `true` if this format is an image.
    pub fn is_image(&self) -> bool {
        !self.is_video()
    }

    /// Detects format from a file path's extension.
    ///
    /// Matching is case-insensitive. Returns `None` for unrecognized
    /// extensions or paths without an extension.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::Path;
    /// use vidsaver_common::MediaFormat;
    ///
    /// assert_eq!(
    ///     MediaFormat::detect_from_extension(Path::new("photo.JPG")),
    ///     Some(MediaFormat::Jpeg),
    /// );
    /// assert_eq!(
    ///     MediaFormat::detect_from_extension(Path::new("no_ext")),
    ///     None,
    /// );
    /// ```
    pub fn detect_from_extension(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        Self::from_extension(ext)
    }

    /// Detects format from a file header (magic bytes).
    ///
    /// Requires at least 12 bytes for reliable detection. Returns `None`
    /// if the header doesn't match any known signature.
    ///
    /// # Examples
    ///
    /// ```
    /// use vidsaver_common::MediaFormat;
    ///
    /// let png_header = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0d";
    /// assert_eq!(
    ///     MediaFormat::detect_from_bytes(png_header),
    ///     Some(MediaFormat::Png),
    /// );
    /// ```
    pub fn detect_from_bytes(header: &[u8]) -> Option<Self> {
        if header.len() < 4 {
            return None;
        }

        // PNG: 89 50 4E 47
        if header.starts_with(b"\x89PNG") {
            return Some(Self::Png);
        }

        // JPEG: FF D8 FF
        if header.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Some(Self::Jpeg);
        }

        // GIF: "GIF87a" or "GIF89a"
        if header.starts_with(b"GIF8") {
            return Some(Self::Gif);
        }

        // BMP: "BM"
        if header.starts_with(b"BM") {
            return Some(Self::Bmp);
        }

        // RIFF-based: WebP has "RIFF....WEBP"
        if header.len() >= 12 && header.starts_with(b"RIFF") && &header[8..12] == b"WEBP" {
            return Some(Self::Webp);
        }

        // FLV: "FLV\x01"
        if header.starts_with(b"FLV\x01") {
            return Some(Self::Flv);
        }

        // AVI: "RIFF....AVI "
        if header.len() >= 12 && header.starts_with(b"RIFF") && &header[8..12] == b"AVI " {
            return Some(Self::Avi);
        }

        // Matroska/WebM: EBML header 1A 45 DF A3
        if header.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
            // Both MKV and WebM use EBML. Without parsing the DocType
            // element we cannot distinguish them, so default to MKV.
            return Some(Self::Mkv);
        }

        // MPEG-TS: sync byte 0x47, repeated at 188-byte intervals
        if header[0] == 0x47 && (header.len() < 189 || header[188] == 0x47) {
            return Some(Self::Ts);
        }

        // HEIF/HEIC: ISO BMFF with "ftyp" at offset 4, brand "heic" / "heix" / "mif1"
        if header.len() >= 12 && &header[4..8] == b"ftyp" {
            return detect_ftyp_format(header);
        }

        None
    }

    /// Returns all recognized video file extensions (lowercase).
    ///
    /// # Examples
    ///
    /// ```
    /// use vidsaver_common::MediaFormat;
    ///
    /// let exts = MediaFormat::video_extensions();
    /// assert!(exts.contains(&"mp4"));
    /// assert!(exts.contains(&"mkv"));
    /// assert!(!exts.contains(&"png"));
    /// ```
    pub fn video_extensions() -> &'static [&'static str] {
        &[
            "mkv", "mp4", "avi", "webm", "flv", "mov", "wmv", "ts", "m4v",
        ]
    }

    /// Returns all recognized image file extensions (lowercase),
    /// including alternate spellings (e.g. `jpeg`, `heic`).
    ///
    /// # Examples
    ///
    /// ```
    /// use vidsaver_common::MediaFormat;
    ///
    /// let exts = MediaFormat::image_extensions();
    /// assert!(exts.contains(&"jpg"));
    /// assert!(exts.contains(&"jpeg"));
    /// assert!(!exts.contains(&"mp4"));
    /// ```
    pub fn image_extensions() -> &'static [&'static str] {
        &["jpg", "jpeg", "heif", "heic", "gif", "png", "bmp", "webp"]
    }

    /// Maps a case-insensitive extension string to a format.
    fn from_extension(ext: &str) -> Option<Self> {
        // Convert to lowercase for case-insensitive matching.
        match ext.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "heif" | "heic" => Some(Self::Heif),
            "gif" => Some(Self::Gif),
            "png" => Some(Self::Png),
            "bmp" => Some(Self::Bmp),
            "webp" => Some(Self::Webp),
            "mkv" => Some(Self::Mkv),
            "mp4" => Some(Self::Mp4),
            "avi" => Some(Self::Avi),
            "webm" => Some(Self::Webm),
            "flv" => Some(Self::Flv),
            "mov" => Some(Self::Mov),
            "wmv" => Some(Self::Wmv),
            "ts" => Some(Self::Ts),
            "m4v" => Some(Self::M4v),
            _ => None,
        }
    }
}

/// Detects format from an ISO BMFF `ftyp` box.
///
/// The `header` must have `ftyp` at bytes 4..8. The major brand at
/// bytes 8..12 determines the format.
fn detect_ftyp_format(header: &[u8]) -> Option<MediaFormat> {
    let brand = &header[8..12];
    match brand {
        b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" => Some(MediaFormat::Heif),
        b"mp41" | b"mp42" | b"isom" | b"avc1" | b"iso2" | b"MSNV" | b"dash" => {
            Some(MediaFormat::Mp4)
        }
        b"M4V " | b"M4VH" | b"M4VP" => Some(MediaFormat::M4v),
        b"qt  " => Some(MediaFormat::Mov),
        _ => None,
    }
}

impl std::fmt::Display for MediaFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Jpeg => "JPEG",
            Self::Heif => "HEIF",
            Self::Gif => "GIF",
            Self::Png => "PNG",
            Self::Bmp => "BMP",
            Self::Webp => "WebP",
            Self::Mkv => "MKV",
            Self::Mp4 => "MP4",
            Self::Avi => "AVI",
            Self::Webm => "WebM",
            Self::Flv => "FLV",
            Self::Mov => "MOV",
            Self::Wmv => "WMV",
            Self::Ts => "TS",
            Self::M4v => "M4V",
        };
        f.write_str(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- Extension detection ---

    #[test]
    fn test_detect_all_image_extensions() {
        let cases = [
            ("photo.jpg", MediaFormat::Jpeg),
            ("photo.jpeg", MediaFormat::Jpeg),
            ("photo.heif", MediaFormat::Heif),
            ("photo.heic", MediaFormat::Heif),
            ("anim.gif", MediaFormat::Gif),
            ("image.png", MediaFormat::Png),
            ("image.bmp", MediaFormat::Bmp),
            ("image.webp", MediaFormat::Webp),
        ];
        for (file, expected) in &cases {
            let result = MediaFormat::detect_from_extension(Path::new(file));
            assert_eq!(result, Some(*expected), "failed for {file}");
        }
    }

    #[test]
    fn test_detect_all_video_extensions() {
        let cases = [
            ("movie.mkv", MediaFormat::Mkv),
            ("movie.mp4", MediaFormat::Mp4),
            ("movie.avi", MediaFormat::Avi),
            ("movie.webm", MediaFormat::Webm),
            ("movie.flv", MediaFormat::Flv),
            ("movie.mov", MediaFormat::Mov),
            ("movie.wmv", MediaFormat::Wmv),
            ("movie.ts", MediaFormat::Ts),
            ("movie.m4v", MediaFormat::M4v),
        ];
        for (file, expected) in &cases {
            let result = MediaFormat::detect_from_extension(Path::new(file));
            assert_eq!(result, Some(*expected), "failed for {file}");
        }
    }

    #[test]
    fn test_extension_case_insensitive() {
        assert_eq!(
            MediaFormat::detect_from_extension(Path::new("photo.JPG")),
            Some(MediaFormat::Jpeg),
        );
        assert_eq!(
            MediaFormat::detect_from_extension(Path::new("video.MP4")),
            Some(MediaFormat::Mp4),
        );
        assert_eq!(
            MediaFormat::detect_from_extension(Path::new("image.Png")),
            Some(MediaFormat::Png),
        );
    }

    #[test]
    fn test_unknown_extension_returns_none() {
        assert_eq!(
            MediaFormat::detect_from_extension(Path::new("file.txt")),
            None
        );
        assert_eq!(
            MediaFormat::detect_from_extension(Path::new("file.doc")),
            None
        );
    }

    #[test]
    fn test_no_extension_returns_none() {
        assert_eq!(MediaFormat::detect_from_extension(Path::new("noext")), None);
        assert_eq!(MediaFormat::detect_from_extension(Path::new("")), None);
    }

    // --- Magic byte detection ---

    #[test]
    fn test_detect_png_magic() {
        let header = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Png)
        );
    }

    #[test]
    fn test_detect_jpeg_magic() {
        let header = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Jpeg)
        );
    }

    #[test]
    fn test_detect_gif_magic() {
        assert_eq!(
            MediaFormat::detect_from_bytes(b"GIF89a\x00\x00\x00\x00\x00\x00"),
            Some(MediaFormat::Gif),
        );
        assert_eq!(
            MediaFormat::detect_from_bytes(b"GIF87a\x00\x00\x00\x00\x00\x00"),
            Some(MediaFormat::Gif),
        );
    }

    #[test]
    fn test_detect_bmp_magic() {
        let header = b"BM\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Bmp)
        );
    }

    #[test]
    fn test_detect_webp_magic() {
        let header = b"RIFF\x00\x00\x00\x00WEBP";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Webp)
        );
    }

    #[test]
    fn test_detect_flv_magic() {
        let header = b"FLV\x01\x05\x00\x00\x00\x09\x00\x00\x00";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Flv)
        );
    }

    #[test]
    fn test_detect_avi_magic() {
        let header = b"RIFF\x00\x00\x00\x00AVI ";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Avi)
        );
    }

    #[test]
    fn test_detect_mkv_magic() {
        let header = b"\x1A\x45\xDF\xA3\x93\x42\x82\x88matroska";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Mkv)
        );
    }

    #[test]
    fn test_detect_ts_magic() {
        // Single sync byte with short buffer
        let header = b"\x47\x40\x00\x10";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Ts)
        );
    }

    #[test]
    fn test_detect_mp4_ftyp() {
        let header = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Mp4)
        );
    }

    #[test]
    fn test_detect_mp4_isom_brand() {
        let header = b"\x00\x00\x00\x18ftypisom\x00\x00\x00\x00";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Mp4)
        );
    }

    #[test]
    fn test_detect_heif_ftyp() {
        let header = b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Heif)
        );
    }

    #[test]
    fn test_detect_mov_ftyp() {
        let header = b"\x00\x00\x00\x18ftypqt  \x00\x00\x00\x00";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::Mov)
        );
    }

    #[test]
    fn test_detect_m4v_ftyp() {
        let header = b"\x00\x00\x00\x18ftypM4V \x00\x00\x00\x00";
        assert_eq!(
            MediaFormat::detect_from_bytes(header),
            Some(MediaFormat::M4v)
        );
    }

    #[test]
    fn test_too_short_header_returns_none() {
        assert_eq!(MediaFormat::detect_from_bytes(b""), None);
        assert_eq!(MediaFormat::detect_from_bytes(b"\x89P"), None);
        assert_eq!(MediaFormat::detect_from_bytes(b"\xFF\xD8"), None);
    }

    #[test]
    fn test_unknown_magic_returns_none() {
        let header = b"\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
        assert_eq!(MediaFormat::detect_from_bytes(header), None);
    }

    // --- Category helpers ---

    #[test]
    fn test_is_video_for_all_video_formats() {
        let videos = [
            MediaFormat::Mkv,
            MediaFormat::Mp4,
            MediaFormat::Avi,
            MediaFormat::Webm,
            MediaFormat::Flv,
            MediaFormat::Mov,
            MediaFormat::Wmv,
            MediaFormat::Ts,
            MediaFormat::M4v,
        ];
        for fmt in &videos {
            assert!(fmt.is_video(), "{fmt:?} should be video");
            assert!(!fmt.is_image(), "{fmt:?} should not be image");
        }
    }

    #[test]
    fn test_is_image_for_all_image_formats() {
        let images = [
            MediaFormat::Jpeg,
            MediaFormat::Heif,
            MediaFormat::Gif,
            MediaFormat::Png,
            MediaFormat::Bmp,
            MediaFormat::Webp,
        ];
        for fmt in &images {
            assert!(fmt.is_image(), "{fmt:?} should be image");
            assert!(!fmt.is_video(), "{fmt:?} should not be video");
        }
    }

    // --- Extension lists ---

    #[test]
    fn test_video_extensions_all_detected_as_video() {
        for ext in MediaFormat::video_extensions() {
            let path = Path::new("test").with_extension(ext);
            let fmt = MediaFormat::detect_from_extension(&path);
            assert!(
                fmt.is_some_and(|f| f.is_video()),
                "video extension {ext:?} was not detected as video",
            );
        }
    }

    #[test]
    fn test_image_extensions_all_detected_as_image() {
        for ext in MediaFormat::image_extensions() {
            let path = Path::new("test").with_extension(ext);
            let fmt = MediaFormat::detect_from_extension(&path);
            assert!(
                fmt.is_some_and(|f| f.is_image()),
                "image extension {ext:?} was not detected as image",
            );
        }
    }

    // --- Display ---

    #[test]
    fn test_display() {
        assert_eq!(MediaFormat::Jpeg.to_string(), "JPEG");
        assert_eq!(MediaFormat::Mp4.to_string(), "MP4");
        assert_eq!(MediaFormat::Webp.to_string(), "WebP");
        assert_eq!(MediaFormat::Webm.to_string(), "WebM");
    }

    #[test]
    fn test_display_all_formats() {
        let all_formats = [
            (MediaFormat::Jpeg, "JPEG"),
            (MediaFormat::Heif, "HEIF"),
            (MediaFormat::Gif, "GIF"),
            (MediaFormat::Png, "PNG"),
            (MediaFormat::Bmp, "BMP"),
            (MediaFormat::Webp, "WebP"),
            (MediaFormat::Mkv, "MKV"),
            (MediaFormat::Mp4, "MP4"),
            (MediaFormat::Avi, "AVI"),
            (MediaFormat::Webm, "WebM"),
            (MediaFormat::Flv, "FLV"),
            (MediaFormat::Mov, "MOV"),
            (MediaFormat::Wmv, "WMV"),
            (MediaFormat::Ts, "TS"),
            (MediaFormat::M4v, "M4V"),
        ];
        for (fmt, name) in all_formats {
            assert_eq!(fmt.to_string(), name, "Display wrong for {fmt:?}");
        }
    }

    // --- Fixture file simulation (detect from both extension AND bytes) ---

    /// Generates a minimal valid header for each format and verifies
    /// that `detect_from_bytes` returns the expected format.
    #[test]
    #[allow(clippy::too_many_lines)] // Reason: data-driven test with all formats
    fn test_fixture_detection_all_magic_formats() {
        // (header bytes, expected format, description)
        let fixtures: &[(&[u8], MediaFormat, &str)] = &[
            (
                b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR",
                MediaFormat::Png,
                "PNG 8-byte signature",
            ),
            (
                b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01",
                MediaFormat::Jpeg,
                "JPEG JFIF",
            ),
            (
                b"\xFF\xD8\xFF\xE1\x00\x00Exif\x00\x00",
                MediaFormat::Jpeg,
                "JPEG Exif",
            ),
            (
                b"GIF89a\x01\x00\x01\x00\x80\x00",
                MediaFormat::Gif,
                "GIF89a 1x1",
            ),
            (
                b"GIF87a\x01\x00\x01\x00\x80\x00",
                MediaFormat::Gif,
                "GIF87a 1x1",
            ),
            (
                b"BM\x36\x00\x00\x00\x00\x00\x00\x00\x36\x00",
                MediaFormat::Bmp,
                "BMP header",
            ),
            (
                b"RIFF\x24\x00\x00\x00WEBPVP8 ",
                MediaFormat::Webp,
                "WebP VP8",
            ),
            (
                b"FLV\x01\x05\x00\x00\x00\x09\x00\x00\x00",
                MediaFormat::Flv,
                "FLV version 1",
            ),
            (
                b"RIFF\x00\x10\x00\x00AVI LIST",
                MediaFormat::Avi,
                "AVI RIFF container",
            ),
            (
                b"\x1A\x45\xDF\xA3\x93\x42\x82\x88matroska",
                MediaFormat::Mkv,
                "Matroska EBML",
            ),
            (
                b"\x47\x40\x00\x10\x00\x00\x00\x00\x00\x00\x00\x00",
                MediaFormat::Ts,
                "MPEG-TS sync",
            ),
            // ISO BMFF ftyp variants
            (
                b"\x00\x00\x00\x1Cftypmp42\x00\x00\x00\x00mp42",
                MediaFormat::Mp4,
                "MP4 mp42 brand",
            ),
            (
                b"\x00\x00\x00\x1Cftypisom\x00\x00\x00\x00isom",
                MediaFormat::Mp4,
                "MP4 isom brand",
            ),
            (
                b"\x00\x00\x00\x1Cftypavc1\x00\x00\x00\x00avc1",
                MediaFormat::Mp4,
                "MP4 avc1 brand",
            ),
            (
                b"\x00\x00\x00\x1Cftypheic\x00\x00\x00\x00heic",
                MediaFormat::Heif,
                "HEIF heic brand",
            ),
            (
                b"\x00\x00\x00\x1Cftypheix\x00\x00\x00\x00heix",
                MediaFormat::Heif,
                "HEIF heix brand",
            ),
            (
                b"\x00\x00\x00\x1Cftypmif1\x00\x00\x00\x00mif1",
                MediaFormat::Heif,
                "HEIF mif1 brand",
            ),
            (
                b"\x00\x00\x00\x1Cftypqt  \x00\x00\x00\x00qt  ",
                MediaFormat::Mov,
                "QuickTime qt brand",
            ),
            (
                b"\x00\x00\x00\x1CftypM4V \x00\x00\x00\x00M4V ",
                MediaFormat::M4v,
                "M4V brand",
            ),
        ];

        for (header, expected, desc) in fixtures {
            let result = MediaFormat::detect_from_bytes(header);
            assert_eq!(
                result,
                Some(*expected),
                "fixture '{desc}' should detect as {expected:?}, got {result:?}",
            );
        }
    }

    /// Tests that writing fixture bytes to temp files and detecting
    /// from both extension and bytes produces consistent results.
    #[test]
    fn test_fixture_files_extension_matches_bytes() {
        let fixtures: &[(&str, &[u8], MediaFormat)] = &[
            (
                "test.png",
                b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0d",
                MediaFormat::Png,
            ),
            (
                "test.jpg",
                b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01",
                MediaFormat::Jpeg,
            ),
            (
                "test.gif",
                b"GIF89a\x01\x00\x01\x00\x80\x00",
                MediaFormat::Gif,
            ),
            (
                "test.bmp",
                b"BM\x36\x00\x00\x00\x00\x00\x00\x00\x36\x00",
                MediaFormat::Bmp,
            ),
            (
                "test.webp",
                b"RIFF\x24\x00\x00\x00WEBPVP8 ",
                MediaFormat::Webp,
            ),
            (
                "test.flv",
                b"FLV\x01\x05\x00\x00\x00\x09\x00\x00\x00",
                MediaFormat::Flv,
            ),
            (
                "test.avi",
                b"RIFF\x00\x10\x00\x00AVI LIST",
                MediaFormat::Avi,
            ),
            (
                "test.mkv",
                b"\x1A\x45\xDF\xA3\x93\x42\x82\x88matroska",
                MediaFormat::Mkv,
            ),
            (
                "test.ts",
                b"\x47\x40\x00\x10\x00\x00\x00\x00\x00\x00\x00\x00",
                MediaFormat::Ts,
            ),
            (
                "test.mp4",
                b"\x00\x00\x00\x1Cftypmp42\x00\x00\x00\x00",
                MediaFormat::Mp4,
            ),
            (
                "test.mov",
                b"\x00\x00\x00\x1Cftypqt  \x00\x00\x00\x00",
                MediaFormat::Mov,
            ),
            (
                "test.m4v",
                b"\x00\x00\x00\x1CftypM4V \x00\x00\x00\x00",
                MediaFormat::M4v,
            ),
        ];

        let tmp = tempfile::tempdir().expect("tempdir");
        for (filename, header, expected) in fixtures {
            let path = tmp.path().join(filename);
            std::fs::write(&path, header).expect("write fixture");

            let by_ext = MediaFormat::detect_from_extension(&path);
            let by_bytes = MediaFormat::detect_from_bytes(header);
            assert_eq!(
                by_ext,
                Some(*expected),
                "extension detection failed for {filename}",
            );
            assert_eq!(
                by_bytes,
                Some(*expected),
                "bytes detection failed for {filename}",
            );
            assert_eq!(
                by_ext, by_bytes,
                "extension and bytes disagree for {filename}",
            );
        }
    }

    // --- Edge cases ---

    #[test]
    fn test_detect_bytes_exactly_four_bytes() {
        // Minimum for any detection (4 bytes).
        assert_eq!(
            MediaFormat::detect_from_bytes(b"\x89PNG"),
            Some(MediaFormat::Png),
        );
    }

    #[test]
    fn test_ftyp_with_unknown_brand_returns_none() {
        let header = b"\x00\x00\x00\x18ftypXXXX\x00\x00\x00\x00";
        assert_eq!(MediaFormat::detect_from_bytes(header), None);
    }

    #[test]
    fn test_all_zeros_returns_none_or_ts() {
        // All zeros: first byte is 0x00, not 0x47, so not TS.
        // No other magic matches either.
        let zeros = [0u8; 16];
        let result = MediaFormat::detect_from_bytes(&zeros);
        // Bytes 4..8 could be "ftyp" for all zeros? No, they'd be 0x00.
        assert!(result.is_none(), "all zeros should not match: {result:?}",);
    }
}

//! S-155 at the engine boundary: the ffmpeg input URL keeps a file name
//! whole, so ffmpeg's URL parser cannot cut it at `?` or `#` and cannot
//! read `%` as an escape. The table is pure; the runs use the real ffmpeg
//! the CI machines have.

mod url_table {
    use kawaro_engines::ffmpeg::input_url;
    use std::ffi::OsString;
    use std::path::Path;

    #[test]
    fn s155_the_plain_bytes_pass_through_unchanged() {
        // A leading dash, spaces, Arabic, a colon and an empty component.
        let cases = [
            ("-x.mp4", "file:./-x.mp4"),
            ("a b.mp4", "file:./a b.mp4"),
            ("فيديو.mp4", "file:./فيديو.mp4"),
            ("a:b.mp4", "file:./a:b.mp4"),
            ("a//b.mp4", "file:./a//b.mp4"),
        ];
        for (path, url) in cases {
            assert_eq!(input_url(Path::new(path)), OsString::from(url), "{path}");
        }
    }

    // The three bytes ffmpeg's URL parser can eat, on the builds that cut
    // the name at ? or # and percent decode the path. Where the build takes
    // the path literally, as every Windows build this project tests does,
    // the raw bytes are the only URL that opens the file.
    #[cfg(unix)]
    #[test]
    fn s155_only_question_hash_and_percent_are_encoded() {
        let cases = [
            ("clip?final.mp4", "file:./clip%3Ffinal.mp4"),
            ("a#b.mp4", "file:./a%23b.mp4"),
            ("100%.mp4", "file:./100%25.mp4"),
        ];
        for (path, url) in cases {
            assert_eq!(input_url(Path::new(path)), OsString::from(url), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn s155_the_three_bytes_stay_literal() {
        let cases = [
            ("clip?final.mp4", "file:./clip?final.mp4"),
            ("a#b.mp4", "file:./a#b.mp4"),
            ("100%.mp4", "file:./100%.mp4"),
        ];
        for (path, url) in cases {
            assert_eq!(input_url(Path::new(path)), OsString::from(url), "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn s155_absolute_paths_keep_the_file_prefix() {
        assert_eq!(
            input_url(Path::new("/v/50%/a.mp4")),
            OsString::from("file:/v/50%25/a.mp4")
        );
        assert_eq!(
            input_url(Path::new("/v/a b#c.mp4")),
            OsString::from("file:/v/a b%23c.mp4")
        );
    }

    #[cfg(windows)]
    #[test]
    fn s155_absolute_paths_keep_the_file_prefix() {
        assert_eq!(
            input_url(Path::new(r"C:\v\50%\a.mp4")),
            OsString::from(r"file:C:\v\50%\a.mp4")
        );
    }
}

mod real_ffmpeg {
    use kawaro_core::engine::TaskOutcome;
    use kawaro_core::{CancelToken, Engine, Task};
    use kawaro_engines::ffmpeg::FfmpegEngine;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// A one second testsrc clip, written under a safe name and renamed to
    /// the crafted one, so the fixture generator never parses the crafted
    /// name itself.
    fn make_clip(dir: &Path, name: &str) -> PathBuf {
        let safe = dir.join("fixture.mp4");
        let status = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=128x96:rate=25",
                "-t",
                "1",
            ])
            .args(["-c:v", "mpeg4", "-q:v", "6"])
            .arg(&safe)
            .status()
            .expect("ffmpeg runs");
        assert!(status.success(), "fixture generation failed");
        let crafted = dir.join(name);
        std::fs::rename(&safe, &crafted).unwrap();
        crafted
    }

    fn converts(name: &str, out_name: &str) {
        let engine = FfmpegEngine::default();
        assert!(engine.available(), "ffmpeg and ffprobe are required");
        let dir = tempfile::tempdir().unwrap();
        let input = make_clip(dir.path(), name);
        // Matroska accepts the fixture as it is, so the run is a copy and
        // needs no encoder.
        let output = dir.path().join(out_name);
        let t = Task {
            action_id: "test.convert-video".into(),
            op: "convert-video".into(),
            params: toml::from_str("").unwrap(),
            inputs: vec![input],
            output: output.clone(),
        };
        match engine.run(&t, &|_| {}, &CancelToken::new()) {
            Ok(TaskOutcome::Written) => {}
            other => panic!("{name}: expected Written, got {other:?}"),
        }
        assert!(
            output.is_file(),
            "{name}: the output is not next to the input"
        );
        assert!(
            std::fs::metadata(&output).unwrap().len() > 0,
            "{name}: the output is empty"
        );
    }

    #[test]
    fn s155_a_name_with_a_percent_converts_next_to_the_input() {
        converts("100%.mp4", "100%.out.mkv");
    }

    #[test]
    fn s155_a_name_with_a_hash_converts_next_to_the_input() {
        converts("a#b.mp4", "a#b.out.mkv");
    }

    // A question mark is not a legal Windows file name, so this case exists
    // only where the name can exist.
    #[cfg(unix)]
    #[test]
    fn s155_a_name_with_a_question_mark_converts_next_to_the_input() {
        converts("clip?final.mp4", "clip?final.out.mkv");
    }
}

use mossbridge_protocol::{
    LoaderKind, LoaderRef, ManifestSide, ServerFile, compute_revision,
    validate_external_download_url, validate_file_entries, validate_relative_path,
};

fn file(path: &str) -> ServerFile {
    ServerFile {
        path: path.to_string(),
        sha256: "a".repeat(64),
        size: 1,
        url: format!("files/{path}"),
        side: ManifestSide::Client,
    }
}

#[test]
fn rejects_windows_incompatible_paths() {
    for path in [
        "../outside.jar",
        "/absolute.jar",
        "mods\\example.jar",
        "mods/example.jar/",
        "mods/bad?.jar",
        "mods/COM1.txt",
    ] {
        assert!(
            validate_relative_path(path, "test path", false).is_err(),
            "{path} should be rejected"
        );
    }
    assert!(validate_relative_path("mods/example.jar", "test path", false).is_ok());
}

#[test]
fn rejects_file_directory_conflicts_even_when_other_names_sort_between() {
    let files = vec![
        file("mods"),
        file("mods-extra.jar"),
        file("mods/example.jar"),
    ];
    assert!(validate_file_entries(&files).is_err());
}

#[test]
fn rejects_credentials_and_unsafe_external_urls() {
    for url in [
        "https://user@example.com/example.jar",
        "https://example.com:99999/example.jar",
        "file:///tmp/example.jar",
        "https://example.com/example file.jar",
    ] {
        assert!(
            validate_external_download_url(url, "mods/example.jar").is_err(),
            "{url} should be rejected"
        );
    }
    assert!(
        validate_external_download_url(
            "https://cdn.example.com/example.jar?version=1",
            "mods/example.jar"
        )
        .is_ok()
    );
}

#[test]
fn revision_is_stable_for_the_same_manifest_input() {
    let loader = LoaderRef {
        kind: LoaderKind::NeoForge,
        version: "21.1.268".to_string(),
    };
    let files = vec![file("config/settings.toml"), file("mods/example.jar")];
    let first = compute_revision(
        "Test Server",
        "1.0.0",
        "1.21.1",
        Some(&loader),
        "play.example.com:25565",
        &files,
    )
    .unwrap();
    let second = compute_revision(
        "Test Server",
        "1.0.0",
        "1.21.1",
        Some(&loader),
        "play.example.com:25565",
        &files,
    )
    .unwrap();

    assert_eq!(first, second);
    assert_eq!(first.len(), 64);
}

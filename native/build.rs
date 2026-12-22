fn main() {
    #[cfg(feature = "embedded-engine")]
    embedded();
    #[cfg(all(windows, feature = "desktop"))]
    {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        // gpui-ce embeds the PerMonitorV2 Windows manifest via its own build script;
        // only embed the application icon here to avoid duplicate MANIFEST resources.
        winresource::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .compile()
            .expect("Compile Windows icon");
    }
}

#[cfg(feature = "embedded-engine")]
fn embedded() {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=engine/shim.c");
    for name in [
        "ZAGSIP_ENGINE_SOURCES",
        "OPENSSL_ROOT_DIR",
        "OPENSSL_STATIC_LIB_DIR",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let sources = env::var_os("ZAGSIP_ENGINE_SOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../engine/local/baresip/sources")
        });
    for (name, sha) in [
        ("re", "65555dad439de9d6a81b3ee6092b9c096585249b"),
        ("baresip", "9cfab81550acc4bd38d6580d79b45cc6eea65cd6"),
    ] {
        let output = Command::new("git")
            .args(["-C"])
            .arg(sources.join(name))
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git for pinned engine source verification");
        assert!(output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == sha, "Missing/wrong {name} source: run scripts/prepare-embedded-engine.ps1 or set ZAGSIP_ENGINE_SOURCES to pinned sources");
    }
    let windows = env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows";
    let mac = env::var("CARGO_CFG_TARGET_OS").unwrap() == "macos";
    let ssl_root = env::var_os("OPENSSL_ROOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:/Program Files/OpenSSL-Win64"));
    let ssl_lib = env::var_os("OPENSSL_STATIC_LIB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| ssl_root.join("lib/VC/x64/MD"));
    let configure = |source: &std::path::Path, out: &str, target: &str| {
        let mut c = cmake::Config::new(source);
        c.out_dir(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(out))
            .profile("Release")
            .static_crt(false)
            .build_target(target)
            .define("CMAKE_DISABLE_FIND_PACKAGE_ZLIB", "ON")
            .define("OPENSSL_USE_STATIC_LIBS", "TRUE")
            .define("CMAKE_MSVC_RUNTIME_LIBRARY", "MultiThreadedDLL");
        if windows {
            assert!(
                ssl_lib.join("libssl_static.lib").is_file(),
                "Static MD OpenSSL development libraries required"
            );
            c.define("OPENSSL_ROOT_DIR", &ssl_root)
                .define("OPENSSL_SSL_LIBRARY", ssl_lib.join("libssl_static.lib"))
                .define(
                    "OPENSSL_CRYPTO_LIBRARY",
                    ssl_lib.join("libcrypto_static.lib"),
                );
        } else if ssl_root.is_dir() {
            c.define("OPENSSL_ROOT_DIR", &ssl_root);
        }
        c
    };
    let mut re = configure(&sources.join("re"), "re", "re");
    let re = re
        .define("LIBRE_BUILD_SHARED", "OFF")
        .define("LIBRE_BUILD_STATIC", "ON")
        .build();
    let archive_dir = |root: &std::path::Path| {
        if windows {
            root.join("build/Release")
        } else {
            root.join("build")
        }
    };
    let re_lib = archive_dir(&re).join(if windows { "re-static.lib" } else { "libre.a" });
    let audio = if windows {
        "wasapi"
    } else if mac {
        "coreaudio"
    } else {
        "pulse;alsa"
    };
    let modules =
        format!("auconv;auresamp;g711;netroam;stun;turn;ice;{audio};aufile;ausine;echo;srtp");
    let mut sip = configure(&sources.join("baresip"), "baresip", "baresip");
    let sip = sip
        .define("STATIC", "ON")
        .define("MODULES", &modules)
        .define("RE_INCLUDE_DIR", sources.join("re/include"))
        .define("RE_LIBRARY", &re_lib)
        .define("re_DIR", sources.join("re/cmake"))
        .build();
    let mut shim = cc::Build::new();
    if cfg!(feature = "test-fixture") {
        shim.define("ZAGSIP_TEST_FIXTURE", None);
    }
    shim.warnings_into_errors(true)
        .file("engine/shim.c")
        .include(sources.join("re/include"))
        .include(sources.join("baresip/include"))
        .opt_level(2)
        .debug(false)
        .static_crt(false);
    if windows {
        shim.define("WIN32", None)
            .define("_CRT_SECURE_NO_WARNINGS", None)
            .flag("/std:c11");
    }
    shim.compile("zagsip_engine");
    println!(
        "cargo:rustc-link-search=native={}",
        archive_dir(&sip).display()
    );
    println!(
        "cargo:rustc-link-search=native={}",
        archive_dir(&re).display()
    );
    println!(
        "cargo:rustc-link-lib=static={}",
        if windows { "libbaresip" } else { "baresip" }
    );
    println!(
        "cargo:rustc-link-lib=static={}",
        if windows { "re-static" } else { "re" }
    );
    if windows {
        println!("cargo:rustc-link-search=native={}", ssl_lib.display());
        for lib in ["libssl_static", "libcrypto_static"] {
            println!("cargo:rustc-link-lib=static={lib}");
        }
        for lib in [
            "qwave", "iphlpapi", "wsock32", "ws2_32", "dbghelp", "winmm", "gdi32", "crypt32",
            "strmiids", "ole32", "oleaut32", "user32", "uuid", "advapi32", "shell32",
        ] {
            println!("cargo:rustc-link-lib={lib}");
        }
    } else {
        if ssl_root.is_dir() {
            println!(
                "cargo:rustc-link-search=native={}",
                ssl_root.join("lib").display()
            );
        }
        for lib in ["ssl", "crypto"] {
            println!("cargo:rustc-link-lib=static={lib}");
        }
        if mac {
            for framework in [
                "CoreAudio",
                "AudioToolbox",
                "CoreFoundation",
                "SystemConfiguration",
            ] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
            println!("cargo:rustc-link-lib=resolv");
        } else {
            for lib in ["asound", "pulse", "pthread", "dl", "m", "resolv"] {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
    }
}

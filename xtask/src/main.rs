use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, UNIX_EPOCH};
use std::{env, fs};

use serde_json::{Value, json};

const USAGE: &str =
    "usage: cargo xtask header [--check] | wasm | xcframework | dist [--pin] [<dir>] | pin [--check] [<dir-or-zip>]";

const NAME: &str = "shapeof";

const NPM: &str = "@meritt/shapeof-wasm";

const PRODUCT: &str = "ShapeOf";

const BINARYEN: &str = "133";

const WASM_OPT_FLAGS: [&str; 3] = ["-O3", "--strip-debug", "--strip-producers"];

const MACOS: &str = "27.0";

const APPLE_TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];

const CORPUS: &str = "testdata/cases.json";

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["header"] => header(false),
        ["header", "--check"] => header(true),
        ["wasm"] => workspace().and_then(|w| wasm(&w)).map(drop),
        ["xcframework"] => workspace().and_then(|w| xcframework(&w)).map(drop),
        ["dist"] => dist(None, false),
        ["dist", "--pin"] => dist(None, true),
        ["dist", "--pin", dir] => dist(Some(Path::new(dir)), true),
        ["dist", dir] => dist(Some(Path::new(dir)), false),
        ["pin"] => pin(false, None),
        ["pin", "--check"] => pin(true, None),
        ["pin", "--check", dir] => pin(true, Some(Path::new(dir))),
        ["pin", dir] => pin(false, Some(Path::new(dir))),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

fn header(check: bool) -> Result {
    let ffi = root().join(format!("crates/{NAME}-ffi"));
    let path = ffi.join(format!("include/{NAME}.h"));
    let config = cbindgen::Config::from_file(ffi.join("cbindgen.toml"))?;
    let bindings = cbindgen::Builder::new()
        .with_crate(&ffi)
        .with_config(config)
        .generate()
        .map_err(|e| format!("cbindgen: {e}"))?;
    if check {
        let mut fresh = Vec::new();
        bindings.write(&mut fresh);
        if fs::read(&path).map_err(at(path.display()))? != fresh {
            return Err(format!("{} is stale: run `cargo xtask header`", path.display()));
        }
    } else {
        bindings.write_to_file(&path);
    }
    Ok(())
}

fn wasm(workspace: &Workspace) -> Result<PathBuf> {
    let root = root();
    let version = &workspace.version;
    let pkg = root.join("packages/npm");
    let manifest = pkg.join("package.json");
    let npm: Value = serde_json::from_slice(&fs::read(&manifest).map_err(at(manifest.display()))?)
        .map_err(at(manifest.display()))?;
    if npm["version"] != version.as_str() {
        return Err(format!("{} has version {}, Cargo.toml {version}", manifest.display(), npm["version"]));
    }

    let opt = env::var_os("WASM_OPT").map_or_else(|| PathBuf::from("wasm-opt"), PathBuf::from);
    let found = capture(Command::new(&opt).arg("--version"))?;
    if found != format!("wasm-opt version {BINARYEN}") && !found.starts_with(&format!("wasm-opt version {BINARYEN} ")) {
        return Err(format!("{} is {found}, the package is built with binaryen {BINARYEN}", opt.display()));
    }

    run(workspace.release_cargo()?.args([
        "build",
        "-p",
        "shapeof-ffi",
        "--release",
        "--locked",
        "--target",
        "wasm32-unknown-unknown",
    ]))?;
    let out = pkg.join("dist");
    fresh_dir(&out)?;
    run(Command::new(&opt)
        .args(WASM_OPT_FLAGS)
        .arg(workspace.target.join(format!("wasm32-unknown-unknown/release/{NAME}_ffi.wasm")))
        .arg("-o")
        .arg(out.join(format!("{NAME}.wasm"))))?;
    copy(&manifest, &out.join("package.json"))?;
    copy(&root.join("LICENSE"), &out.join("LICENSE"))?;
    let source = pkg.join(format!("{NAME}.js"));
    let module = fs::read_to_string(&source).map_err(at(source.display()))?;
    let mark = "const VERSION = '@VERSION@';";
    if module.matches(mark).count() != 1 {
        return Err(format!("{} must hold `{mark}` once", source.display()));
    }
    write(&out.join(format!("{NAME}.js")), &module.replace(mark, &format!("const VERSION = '{version}';")))?;
    Ok(out)
}

fn xcframework(workspace: &Workspace) -> Result<PathBuf> {
    let root = root();
    header(true)?;
    let mut libraries = Vec::new();
    for target in APPLE_TARGETS {
        run(workspace.release_cargo()?.env("MACOSX_DEPLOYMENT_TARGET", MACOS).args([
            "build",
            "-p",
            &format!("{NAME}-ffi"),
            "--release",
            "--locked",
            "--target",
            target,
        ]))?;
        libraries.push(workspace.target.join(format!("{target}/release/lib{NAME}_ffi.a")));
    }

    let work = root.join("target/staging/xcframework");
    fresh_dir(&work)?;
    let headers = work.join(format!("include/{PRODUCT}FFI"));
    let include = root.join(format!("crates/{NAME}-ffi/include"));
    for file in [format!("{NAME}.h"), "module.modulemap".to_owned()] {
        copy(&include.join(&file), &headers.join(&file))?;
    }
    let library = work.join(format!("lib{NAME}_ffi.a"));
    run(Command::new("lipo").arg("-create").args(&libraries).arg("-output").arg(&library))?;

    let framework = root.join(format!("packages/swift/{PRODUCT}FFI.xcframework"));
    if framework.exists() {
        fs::remove_dir_all(&framework).map_err(at(framework.display()))?;
    }
    run(Command::new("xcodebuild")
        .arg("-create-xcframework")
        .arg("-library")
        .arg(&library)
        .arg("-headers")
        .arg(work.join("include"))
        .arg("-output")
        .arg(&framework))?;
    Ok(framework)
}

fn dist(dir: Option<&Path>, update_pin: bool) -> Result {
    let root = root();
    let workspace = workspace()?;
    let version = &workspace.version;
    let xcode_info = capture(Command::new("xcodebuild").arg("-version"))?;
    let xcode = xcode_info.lines().next().unwrap_or_default();
    let expected = format!("Xcode {}", include_str!("../../.xcode-version").trim());
    if xcode != expected {
        return Err(format!("release packaging requires {expected}, found {xcode}"));
    }
    let dest = dir_or_default(dir, version)?;
    if dest.exists() && fs::read_dir(&dest).map_err(at(dest.display()))?.next().is_some() {
        return Err(format!("{} is not empty", dest.display()));
    }
    let out = root.join("target/staging/release");
    fresh_dir(&out)?;

    swift_version(version, update_pin)?;
    let module = wasm(&workspace)?;
    let framework = xcframework(&workspace)?;

    let npm = format!("{NAME}-v{version}-npm.tgz");
    let xcf = workspace.xcframework_zip();
    let staged = root.join("target/staging/npm");
    fresh_dir(&staged)?;
    copy(&module, &staged)?;
    let pack = root.join("target/staging/pack");
    fresh_dir(&pack)?;
    run(Command::new("pnpm").args(["pack", "--pack-destination"]).arg(&pack).current_dir(&staged))?;
    let packed = format!("{}-{version}.tgz", NPM.trim_start_matches('@').replace('/', "-"));
    copy(&pack.join(packed), &out.join(&npm))?;
    zip(&framework, &out.join(&xcf))?;

    check_npm(&out.join(&npm))?;
    check_swift(&out.join(&xcf))?;

    let npm_sha = sha256(&out.join(&npm))?;
    let checksum = archive_checksum(&out.join(&xcf))?;
    write(&out.join("SHA256SUMS"), &format!("{npm_sha}  {npm}\n{checksum}  {xcf}\n"))?;
    let size = |name: &str| fs::metadata(out.join(name)).map(|m| m.len()).map_err(at(out.join(name).display()));
    let git = |args: &[&str]| capture(Command::new("git").args(args).current_dir(&root));

    let files = json!([
        {
            "name": npm,
            "product": "npm",
            "package": NPM,
            "size": size(&npm)?,
            "sha256": npm_sha,
        },
        {
            "name": xcf,
            "product": "xcframework",
            "module": format!("{PRODUCT}FFI"),
            "targets": APPLE_TARGETS,
            "macos": MACOS,
            "header": format!("{NAME}.h"),
            "size": size(&xcf)?,
            "sha256": checksum,
            "swiftpm_checksum": checksum,
        },
    ]);
    let tools = json!({
        "rustc": capture(rustc().arg("-V"))?,
        "binaryen": BINARYEN,
        "xcode": xcode,
        "node": capture(Command::new("node").arg("--version"))?,
        "pnpm": capture(Command::new("pnpm").arg("--version"))?,
    });
    let manifest = json!({
        "name": NAME,
        "version": version,
        "commit": git(&["rev-parse", "HEAD"])?,
        "dirty": !git(&["status", "--porcelain", "--untracked-files=no"])?.is_empty(),
        "files": files,
        "tools": tools,
    });
    let manifest = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write(&out.join("release-manifest.json"), &format!("{manifest}\n"))?;

    fs::create_dir_all(&dest).map_err(at(dest.display()))?;
    for name in [npm.as_str(), &xcf, "SHA256SUMS", "release-manifest.json"] {
        copy(&out.join(name), &dest.join(name))?;
    }
    if update_pin {
        set_pin(&workspace, &dest.join(&xcf), &checksum, false)?;
    }
    println!("{}", dest.display());
    Ok(())
}

fn check_npm(tgz: &Path) -> Result {
    let root = root();
    let consumer = root.join("target/staging/consumer/npm");
    fresh_dir(&consumer)?;
    write(&consumer.join("package.json"), "{ \"private\": true, \"type\": \"module\" }\n")?;
    run(Command::new("pnpm")
        .args(["add", "--save-dev", "--offline", "--ignore-scripts"])
        .arg(tgz)
        .current_dir(&consumer))?;
    run(Command::new("node")
        .args(["--test", "packages/npm/test/"])
        .env(format!("{}_PACKAGE", NAME.to_uppercase()), &consumer)
        .current_dir(&root))
}

fn check_swift(zip: &Path) -> Result {
    let root = root();
    let consumer = root.join("target/staging/consumer/swift");
    fresh_dir(&consumer)?;
    let package = consumer.join(format!("{NAME}.rs"));
    let manifest = root.join("Package.swift");
    let swift = fs::read_to_string(&manifest).map_err(at(manifest.display()))?;
    let release = release_line(&swift)?;
    write(&package.join("Package.swift"), &swift.replacen(release, &format!("{RELEASE_LINE}nil"), 1))?;
    for item in ["Sources", "Tests"] {
        copy(&root.join("packages/swift").join(item), &package.join("packages/swift").join(item))?;
    }
    run(Command::new("ditto").args(["-x", "-k"]).arg(zip).arg(package.join("packages/swift")))?;
    run(Command::new("swift")
        .arg("test")
        .arg("--package-path")
        .arg(&package)
        .env(format!("{}_CORPUS", NAME.to_uppercase()), root.join(CORPUS)))?;

    let app = consumer.join("app");
    let tools = swift.lines().next().unwrap_or_default();
    write(
        &app.join("Package.swift"),
        &format!(
            "{tools}\n\
             import PackageDescription\n\n\
             let package = Package(\n\
             \x20   name: \"App\",\n\
             \x20   platforms: [.macOS(\"{MACOS}\")],\n\
             \x20   dependencies: [.package(path: \"../{NAME}.rs\")],\n\
             \x20   targets: [.executableTarget(name: \"App\", dependencies: [.product(name: \"{PRODUCT}\", package: \"{NAME}.rs\")])]\n\
             )\n"
        ),
    )?;
    copy(&root.join("packages/swift/Tests/consumer.swift"), &app.join("Sources/App/main.swift"))?;
    run(Command::new("swift").arg("run").arg("--package-path").arg(&app))
}

const RELEASE_LINE: &str = "let release: (url: String, checksum: String)? = ";

fn release_line(swift: &str) -> Result<&str> {
    single(swift.lines().filter(|line| line.starts_with(RELEASE_LINE)), "release pin in Package.swift")
}

fn single<T>(mut items: impl Iterator<Item = T>, what: &str) -> Result<T> {
    match (items.next(), items.next()) {
        (Some(item), None) => Ok(item),
        _ => Err(format!("expected exactly one {what}")),
    }
}

fn pin(check: bool, dir: Option<&Path>) -> Result {
    let workspace = workspace()?;
    let dir = dir_or_default(dir, &workspace.version)?;
    let name = workspace.xcframework_zip();
    if dir.is_file() {
        if dir.file_name() != Some(name.as_ref()) {
            return Err(format!("expected {name}, got {}", dir.display()));
        }
        return set_pin(&workspace, &dir, &archive_checksum(&dir)?, check);
    }
    let archive = dir.join(&name);
    let checksum = archive_checksum(&archive)?;
    let path = dir.join("release-manifest.json");
    let manifest: Value =
        serde_json::from_slice(&fs::read(&path).map_err(at(path.display()))?).map_err(at(path.display()))?;
    let files = manifest["files"].as_array().ok_or("release manifest has no files")?;
    let frameworks = files.iter().filter(|entry| entry["product"] == "xcframework");
    let entry = single(frameworks, "xcframework in the release manifest")?;
    if manifest["name"] != NAME
        || manifest["version"] != workspace.version
        || entry["name"] != name
        || entry["sha256"] != checksum
        || entry["swiftpm_checksum"] != checksum
    {
        return Err(format!("{} does not identify {}", path.display(), archive.display()));
    }
    set_pin(&workspace, &archive, &checksum, check)
}

fn sha256(path: &Path) -> Result<String> {
    let output = capture(Command::new("shasum").args(["-a", "256"]).arg(path))?;
    output.split_whitespace().next().map(str::to_owned).ok_or_else(|| format!("no SHA-256 for {}", path.display()))
}

fn archive_checksum(archive: &Path) -> Result<String> {
    let checksum = sha256(archive)?;
    let swift = capture(Command::new("swift").args(["package", "compute-checksum"]).arg(archive))?;
    if swift != checksum {
        return Err(format!("SwiftPM checksum differs from the SHA-256 of {}", archive.display()));
    }
    Ok(checksum)
}

fn set_pin(workspace: &Workspace, archive: &Path, checksum: &str, check: bool) -> Result {
    let version = &workspace.version;
    let name = workspace.xcframework_zip();
    let repository = &workspace.repository;
    let value = format!(
        "(url: {}, checksum: {})",
        Value::from(format!("{repository}/releases/download/v{version}/{name}")),
        Value::from(checksum)
    );

    let path = root().join("Package.swift");
    let swift = fs::read_to_string(&path).map_err(at(path.display()))?;
    let current = release_line(&swift)?;
    let wanted = format!("{RELEASE_LINE}{value}");
    if check {
        if current != wanted {
            return Err(format!("Package.swift does not pin {} at {checksum}", archive.display()));
        }
        return Ok(());
    }
    write(&path, &swift.replacen(current, &wanted, 1))?;
    println!("Package.swift names {name} {checksum}");
    Ok(())
}

fn dir_or_default(dir: Option<&Path>, version: &str) -> Result<PathBuf> {
    match dir {
        Some(dir) => std::path::absolute(dir).map_err(at(dir.display())),
        None => Ok(root().join(format!("dist/v{version}"))),
    }
}

fn zip(item: &Path, to: &Path) -> Result {
    let parent = item.parent().ok_or_else(|| format!("{} has no parent", item.display()))?;
    let name = item.file_name().ok_or_else(|| format!("{} has no name", item.display()))?;
    let mut entries = Vec::new();
    normalize(item, Path::new(name), &mut entries)?;
    entries.sort();
    let mut list = String::new();
    for entry in &entries {
        let entry = entry.to_str().ok_or_else(|| format!("{} is not UTF-8", entry.display()))?;
        if entry.contains('\n') {
            return Err(format!("{entry:?} cannot be listed for zip"));
        }
        list.push_str(entry);
        list.push('\n');
    }
    if to.exists() {
        fs::remove_file(to).map_err(at(to.display()))?;
    }
    let mut command = Command::new("zip");
    command.args(["-X", "-D", "-q", "-@"]).arg(to).current_dir(parent).env("TZ", "UTC");
    eprintln!("+ {}", show(&command));
    let mut child = command.stdin(Stdio::piped()).spawn().map_err(at("zip"))?;
    let mut stdin = child.stdin.take().ok_or("zip has no stdin")?;
    std::io::Write::write_all(&mut stdin, list.as_bytes()).map_err(at("zip"))?;
    drop(stdin);
    let status = child.wait().map_err(at("zip"))?;
    if status.success() { Ok(()) } else { Err(format!("zip failed: {status}")) }
}

fn normalize(path: &Path, relative: &Path, entries: &mut Vec<PathBuf>) -> Result {
    use std::os::unix::fs::PermissionsExt as _;
    const YEAR_2000: u64 = 946_684_800;
    let meta = fs::symlink_metadata(path).map_err(at(path.display()))?;
    if meta.is_dir() {
        for entry in fs::read_dir(path).map_err(at(path.display()))? {
            let entry = entry.map_err(at(path.display()))?;
            normalize(&entry.path(), &relative.join(entry.file_name()), entries)?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Err(format!("{} is neither a file nor a directory", path.display()));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).map_err(at(path.display()))?;
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(UNIX_EPOCH + Duration::from_secs(YEAR_2000)))
        .map_err(at(path.display()))?;
    entries.push(relative.to_path_buf());
    Ok(())
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask sits in the workspace root").to_path_buf()
}

struct Workspace {
    version: String,
    repository: String,
    target: PathBuf,
}

fn workspace() -> Result<Workspace> {
    let text = capture(cargo().args(["metadata", "--format-version", "1", "--no-deps", "--locked"]))?;
    let metadata: Value = serde_json::from_str(&text).map_err(|e| format!("cargo metadata: {e}"))?;
    let core = metadata["packages"]
        .as_array()
        .and_then(|packages| packages.iter().find(|p| p["name"] == "shapeof-core"))
        .ok_or("cargo metadata has no shapeof-core")?;
    Ok(Workspace {
        version: core["version"].as_str().ok_or("missing crate version")?.to_owned(),
        repository: core["repository"].as_str().ok_or("missing crate repository")?.to_owned(),
        target: PathBuf::from(metadata["target_directory"].as_str().ok_or("missing Cargo target_directory")?),
    })
}

impl Workspace {
    fn xcframework_zip(&self) -> String {
        format!("{NAME}-v{}-xcframework.zip", self.version)
    }

    fn release_cargo(&self) -> Result<Command> {
        let sysroot = capture(rustc().args(["--print", "sysroot"]))?;
        let version = capture(rustc().arg("-vV"))?;
        let commit = version.lines().find_map(|v| v.strip_prefix("commit-hash: ")).ok_or("missing rustc commit")?;
        let home = env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".cargo")))
            .ok_or("missing Cargo home")?;
        let flags = [
            format!("--remap-path-prefix={}=/shapeof", root().display()),
            format!("--remap-path-prefix={}=/cargo", home.display()),
            format!("--remap-path-prefix={}=/target", self.target.display()),
            format!("--remap-path-prefix={sysroot}/lib/rustlib/src/rust=/rustc/{commit}"),
        ];
        let mut command = cargo();
        command.env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f")).env("ZERO_AR_DATE", "1");
        Ok(command)
    }
}

fn swift_version(version: &str, update: bool) -> Result {
    let path = root().join("packages/swift/Sources/ShapeOf/ShapeOf.swift");
    let swift = fs::read_to_string(&path).map_err(at(path.display()))?;
    let prefix = "static let expectedVersion = ";
    let lines = swift.lines().map(str::trim_start).filter(|line| line.starts_with(prefix));
    let current = single(lines, "Swift expectedVersion")?;
    let wanted = format!("{prefix}\"{version}\"");
    if current == wanted {
        return Ok(());
    }
    if !update {
        return Err(format!("Swift expectedVersion differs from {version}: run `cargo xtask dist --pin`"));
    }
    write(&path, &swift.replacen(current, &wanted, 1))
}

fn rustc() -> Command {
    let mut command = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    command.current_dir(root());
    command
}

fn cargo() -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(root());
    command
}

fn run(command: &mut Command) -> Result {
    eprintln!("+ {}", show(command));
    let status = command.status().map_err(at(show(command)))?;
    if status.success() { Ok(()) } else { Err(format!("{} failed: {status}", show(command))) }
}

fn capture(command: &mut Command) -> Result<String> {
    let output = command.stderr(Stdio::inherit()).output().map_err(at(show(command)))?;
    if !output.status.success() {
        return Err(format!("{} failed: {}", show(command), output.status));
    }
    String::from_utf8(output.stdout).map(|s| s.trim().to_owned()).map_err(at(show(command)))
}

fn show(command: &Command) -> String {
    let mut words = vec![command.get_program().to_string_lossy()];
    words.extend(command.get_args().map(|arg| arg.to_string_lossy()));
    words.join(" ")
}

fn fresh_dir(path: &Path) -> Result {
    if path.exists() {
        fs::remove_dir_all(path).map_err(at(path.display()))?;
    }
    fs::create_dir_all(path).map_err(at(path.display()))
}

fn copy(from: &Path, to: &Path) -> Result {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(at(parent.display()))?;
    }
    if from.is_dir() {
        fs::create_dir_all(to).map_err(at(to.display()))?;
        for entry in fs::read_dir(from).map_err(at(from.display()))? {
            let entry = entry.map_err(at(from.display()))?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(drop).map_err(at(from.display()))
    }
}

fn write(path: &Path, text: &str) -> Result {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(at(parent.display()))?;
    }
    fs::write(path, text).map_err(at(path.display()))
}

fn at<E: Display>(what: impl Display) -> impl FnOnce(E) -> String {
    let what = what.to_string();
    move |error| format!("{what}: {error}")
}

#!/usr/bin/env python3
"""Build a per-user Windows x64 installer from a Hayate PE and an MSYS2 mingw64 prefix."""

import argparse
from hashlib import sha256
import os
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parent.parent

SYSTEM_DLLS = {
    "advapi32", "bcrypt", "bcryptprimitives", "cfgmgr32", "combase", "comctl32", "comdlg32",
    "crypt32", "d3d9", "d3d11", "dcomp", "dinput8", "dnsapi", "dwrite", "dwmapi", "dxgi",
    "gdi32", "gdiplus", "hid", "imm32", "iphlpapi", "kernel32", "msimg32", "msvcrt", "netapi32",
    "mf", "mfplat", "mfreadwrite", "normaliz", "ntdll", "ole32", "oleacc", "oleaut32", "opengl32", "powrprof",
    "propsys", "psapi", "rpcrt4", "secur32", "setupapi", "shell32", "shlwapi",
    "user32", "userenv", "usp10", "uxtheme", "version", "winhttp", "winmm",
    "winspool.drv", "ws2_32", "wtsapi32",
}


def run(*arguments, **kwargs):
    return subprocess.run(arguments, check=True, text=True, **kwargs)


def dependencies(binary, prefix, objdump, helpers):
    installed = {file.name.lower(): file for file in (prefix / "bin").glob("*.dll")}
    included = {}
    pending = [binary, *helpers]
    while pending:
        file = pending.pop()
        imports = run(objdump, "-p", file, capture_output=True).stdout
        for name in re.findall(r"^\s*DLL Name:\s*(\S+)", imports, re.MULTILINE):
            name = name.lower()
            if name in included:
                continue
            if name in installed:
                included[name] = installed[name]
                pending.append(installed[name])
            elif name.removesuffix(".dll") not in SYSTEM_DLLS and not name.startswith(
                ("api-ms-win-", "ext-ms-win-")
            ):
                raise ValueError(f"Missing Windows dependency {name} for {file.name}")
    return included.values()


def stage(binary, prefix, payload, objdump, package_manifest):
    bin_dir = payload / "bin"
    bin_dir.mkdir(parents=True)
    shutil.copy2(binary, bin_dir / "hayate.exe")
    # Upgrade existing pinned executable paths and the old release-smoke entry point.
    shutil.copy2(binary, bin_dir / "kaze.exe")
    css_worker = binary.with_name("hayate-css-worker.exe")
    if list(dependencies(css_worker, prefix, objdump, [])):
        raise ValueError("The CSS sandbox executable must depend only on Windows system DLLs")
    shutil.copy2(css_worker, bin_dir / css_worker.name)
    helpers = sorted((prefix / "bin").glob("gspawn-win64-helper*.exe"))
    runtime_files = [*dependencies(binary, prefix, objdump, helpers), *helpers]
    for file in runtime_files:
        shutil.copy2(file, bin_dir / file.name)
    dlls = sorted(file.name for file in bin_dir.glob("*.dll"))
    (bin_dir / "sandbox-runtime.txt").write_text("\n".join(dlls) + "\n", encoding="utf-8")

    schemas = payload / "share/glib-2.0/schemas"
    schemas.mkdir(parents=True)
    for file in (prefix / "share/glib-2.0/schemas").glob("*.gschema.xml"):
        shutil.copy2(file, schemas / file.name)
    run("glib-compile-schemas", "--strict", schemas)
    for theme in ("hicolor", "Adwaita", "AdwaitaLegacy"):
        source = prefix / "share/icons" / theme
        if source.is_dir():
            shutil.copytree(source, payload / "share/icons" / theme)

    shutil.copytree(prefix / "etc/fonts", payload / "etc/fonts")

    fonts = payload / "share/hayate/fonts"
    fonts.mkdir(parents=True)
    (fonts.parent / "distribution").write_text("windows-installer\n", encoding="ascii")
    for file in (ROOT / "packaging" / "fonts").iterdir():
        shutil.copy2(file, fonts / file.name)

    docs = payload / "licenses"
    shutil.copytree(ROOT / "LICENSES", docs / "hayate")
    shutil.copy2(ROOT / "LICENSE", docs / "hayate/Hayate-MPL-2.0.txt")
    shutil.copy2(
        Path(os.environ.get("HAYATE_LICENSES_HTML") or os.environ.get("KAZE_LICENSES_HTML")
             or ROOT / "OPEN_SOURCE_LICENSES.html"),
        docs / "hayate/OPEN_SOURCE_LICENSES.html",
    )
    shutil.copy2(ROOT / "packaging" / "fonts" / "OFL.txt", docs / "hayate/fonts-OFL.txt")
    shutil.copytree(prefix / "share/licenses", docs / "msys2")
    (docs / "native-files.sha256").write_text(
        "".join(f"{sha256(path.read_bytes()).hexdigest()}  bin/{path.name}\n"
                for path in sorted(runtime_files)),
        encoding="utf-8",
    )
    if package_manifest:
        shutil.copy2(package_manifest, docs / "msys2-packages.txt")


def package_version():
    version = re.search(r'^version\s*=\s*"([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"),
                        re.MULTILINE).group(1)
    file_version = ".".join((version.split("-", 1)[0].split(".") + ["0"] * 4)[:4])
    return version, file_version


def associations():
    # Advertise candidates in Default Apps and Open With. Windows owns UserChoice.
    caps = r"Software\HayateBrowser\Capabilities"
    classes = r"Software\Classes"
    exe = r"$INSTDIR\bin\hayate.exe"
    install = [
        rf'  WriteRegStr HKCU "{caps}" "ApplicationName" "Hayate Browser"',
        rf'  WriteRegStr HKCU "{caps}" "ApplicationDescription" "Browse the web and open local documents with Hayate."',
        rf'  WriteRegStr HKCU "{caps}" "ApplicationIcon" "{exe},0"',
        rf'  WriteRegStr HKCU "Software\RegisteredApplications" "Hayate Browser" "{caps}"',
    ]
    remove = [
        r'  DeleteRegValue HKCU "Software\RegisteredApplications" "Hayate Browser"',
        rf'  DeleteRegKey HKCU "{caps}"',
        r'  DeleteRegKey /ifempty HKCU "Software\HayateBrowser"',
    ]
    groups = {
        "URL": ("http", "https", "file"),
        "HTML": (".html", ".htm", ".xhtml", ".xht"),
        "Text": (".txt",),
        "PDF": (".pdf",),
        "Image": (".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"),
    }
    for kind, names in groups.items():
        progid = f"HayateBrowser.{kind}"
        key = classes + "\\" + progid
        install.extend([
            rf'  WriteRegStr HKCU "{key}" "" "Hayate Browser {kind}"',
            rf'  WriteRegStr HKCU "{key}\DefaultIcon" "" "{exe},0"',
            rf"""  WriteRegStr HKCU "{key}\shell\open\command" "" '"{exe}" --browse "%1"'""",
        ])
        remove.append(rf'  DeleteRegKey HKCU "{key}"')
        if kind == "URL":
            install.append(rf'  WriteRegStr HKCU "{key}" "URL Protocol" ""')
        for name in names:
            group = "URLAssociations" if kind == "URL" else "FileAssociations"
            install.append(rf'  WriteRegStr HKCU "{caps}\{group}" "{name}" "{progid}"')
            if name.startswith("."):
                choices = rf"{classes}\{name}\OpenWithProgids"
                install.append(rf'  WriteRegStr HKCU "{choices}" "{progid}" ""')
                remove.append(rf'  DeleteRegValue HKCU "{choices}" "{progid}"')
                remove.append(rf'  DeleteRegKey /ifempty HKCU "{choices}"')
    notify = """  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'"""
    return "\n".join(install + [notify]), "\n".join(remove + [notify])


def installer_script(payload, output):
    files = sorted(path.relative_to(payload) for path in payload.rglob("*") if path.is_file())
    directories = sorted({path.parent for path in files}, key=lambda path: (len(path.parts), path))
    install = []
    for directory in directories:
        target = str(directory).replace("/", "\\")
        install.append(f'  SetOutPath "$INSTDIR\\{target}"')
        for path in files:
            if path.parent == directory:
                install.append(f'  File "{payload / path}"')
    uninstall = ['  Delete "$INSTDIR\\' + str(path).replace("/", "\\") + '"' for path in files]
    for directory in sorted({parent for path in files for parent in path.parents if str(parent) != "."},
                            key=lambda path: (len(path.parts), path), reverse=True):
        uninstall.append('  RMDir "$INSTDIR\\' + str(directory).replace("/", "\\") + '"')
    sections = "\n".join(install)
    cleanup = "\n".join(uninstall)
    register, unregister = associations()

    version, file_version = package_version()

    return f'''
Target amd64-unicode
Unicode true
SilentInstall silent
Name "Hayate Browser"
Caption "Hayate Browser Setup"
BrandingText "Hayate Browser {version}"
OutFile "{output}"
InstallDir "$LOCALAPPDATA\\Programs\\Kaze Browser"
InstallDirRegKey HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KazeBrowser" "InstallLocation"
RequestExecutionLevel user
Icon "{ROOT / 'packaging' / 'hayate-icon.ico'}"
UninstallIcon "{ROOT / 'packaging' / 'hayate-icon.ico'}"
VIProductVersion "{file_version}"
VIAddVersionKey "ProductName" "Hayate Browser"
VIAddVersionKey "ProductVersion" "{version}"
VIAddVersionKey "FileDescription" "Hayate Browser Setup"
VIAddVersionKey "FileVersion" "{version}"
VIAddVersionKey "LegalCopyright" "Hayate Browser"
SetCompressor /SOLID lzma
XPStyle on
SetFont "Yu Gothic UI" 9
ShowInstDetails hide
ShowUninstDetails hide

!include "MUI2.nsh"

!define MUI_UNICON "{ROOT / 'packaging' / 'hayate-icon.ico'}"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "{ROOT / 'packaging' / 'hayate-header.bmp'}"
!define MUI_UNCONFIRMPAGE_TEXT_TOP "$(RemoveMessage)"

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Japanese"
LangString RemoveMessage ${{LANG_ENGLISH}} "Remove Hayate Browser from this PC?$\\r$\\n$\\r$\\nBookmarks, history and other user data will be kept."
LangString RemoveMessage ${{LANG_JAPANESE}} "Hayate Browser をこの PC から削除します。$\\r$\\n$\\r$\\nブックマークや閲覧履歴などのユーザーデータは削除されません。"
LangString CheckSandbox ${{LANG_ENGLISH}} "Checking the CSS sandbox..."
LangString CheckSandbox ${{LANG_JAPANESE}} "CSS サンドボックスを確認しています..."
LangString SandboxFailure ${{LANG_ENGLISH}} "Sandbox setup failed (exit code $0)."
LangString SandboxFailure ${{LANG_JAPANESE}} "サンドボックスの準備に失敗しました (終了コード $0)。"
LangString CheckFailure ${{LANG_ENGLISH}} "Could not start the setup check."
LangString CheckFailure ${{LANG_JAPANESE}} "セットアップ確認プログラムを起動できませんでした。"


Function .onInit
  SetShellVarContext current
FunctionEnd

Function un.onInit
  SetShellVarContext current
FunctionEnd

Section "Install"
  StrCpy $1 0
  ClearErrors
{sections}
  IfErrors install_failed
  SetOutPath "$INSTDIR\\bin"
  DetailPrint "$(CheckSandbox)"
  Delete "$INSTDIR\\css-sandbox-install.log"
  StrCpy $2 0
sandbox_attempt:
  ClearErrors
  ExecWait '"$INSTDIR\\bin\\hayate.exe" --prepare-installed-worker' $0
  IfErrors sandbox_launch_failed
  StrCmp $0 0 sandbox_ready
  IntOp $2 $2 + 1
  StrCmp $2 1 sandbox_attempt
  DetailPrint "$(SandboxFailure)"
  ClearErrors
  FileOpen $3 "$INSTDIR\\css-sandbox-install.log" r
  IfErrors sandbox_ready
  FileReadUTF16LE $3 $4
  FileClose $3
  DetailPrint "$4"
  Goto sandbox_ready
sandbox_launch_failed:
  DetailPrint "$(CheckFailure)"
sandbox_ready:
  ClearErrors
  Delete "$SMPROGRAMS\\Kaze Browser.lnk"
  CreateShortCut "$SMPROGRAMS\\Hayate Browser.lnk" "$INSTDIR\\bin\\hayate.exe"
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KazeBrowser" "DisplayIcon" "$INSTDIR\\bin\\hayate.exe,0"
{register}
  WriteUninstaller "$INSTDIR\\Uninstall.exe"
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KazeBrowser" "DisplayName" "Hayate Browser"
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KazeBrowser" "DisplayVersion" "{version}"
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KazeBrowser" "UninstallString" '"$INSTDIR\\Uninstall.exe"'
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KazeBrowser" "InstallLocation" "$INSTDIR"
  IfErrors install_failed
  SetErrorLevel $1
  Goto install_done
install_failed:
  SetErrorLevel 2
install_done:
SectionEnd

Section "Uninstall"
{unregister}
  Delete "$SMPROGRAMS\\Hayate Browser.lnk"
  DeleteRegKey HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KazeBrowser"
{cleanup}
  Delete "$INSTDIR\\css-sandbox-install.log"
  Delete "$INSTDIR\\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
'''


def build_setup(compiler, windres, directory):
    source = ROOT / "packaging"
    resources = directory / "setup.o"
    setup = directory / "HayateSetup.exe"
    run(windres, "--codepage=65001", "-I", source, "-i", source / "setup.rc", "-o", resources)
    run(
        compiler, "-std=c11", "-Os", "-Wall", "-Wextra", "-municode", "-mwindows",
        "-static-libgcc", "-s",
        source / "setup.c", resources, "-o", setup, "-lcomctl32", "-lshlwapi",
        "-lshell32", "-lgdi32",
    )
    return setup


def launcher_script(setup, backend, output):
    version, file_version = package_version()
    return f'''
Target amd64-unicode
Unicode true
Name "Hayate Browser"
OutFile "{output}"
InstallDir "$LOCALAPPDATA\\Programs\\Kaze Browser"
InstallDirRegKey HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KazeBrowser" "InstallLocation"
RequestExecutionLevel user
Icon "{ROOT / 'packaging' / 'hayate-icon.ico'}"
VIProductVersion "{file_version}"
VIAddVersionKey "ProductName" "Hayate Browser"
VIAddVersionKey "ProductVersion" "{version}"
VIAddVersionKey "FileDescription" "Hayate Browser Setup"
VIAddVersionKey "FileVersion" "{version}"
VIAddVersionKey "LegalCopyright" "Hayate Browser"
SetCompress off

Function .onInit
  StrCpy $1 0
  IfSilent 0 interactive
  StrCpy $1 1
interactive:
  SetSilent silent
FunctionEnd

Section
  InitPluginsDir
  ClearErrors
  SetOutPath "$PLUGINSDIR"
  File /oname=HayateSetup.exe "{setup}"
  File /oname=HayatePayload.exe "{backend}"
  IfErrors failed
  StrCmp $1 1 unattended
  ExecWait '"$PLUGINSDIR\\HayateSetup.exe" "$INSTDIR\\."' $0
  IfErrors failed
  Goto done
unattended:
  ExecWait '"$PLUGINSDIR\\HayatePayload.exe" /S /D=$INSTDIR' $0
  IfErrors failed
  Goto done
failed:
  StrCpy $0 2
done:
  SetErrorLevel $0
SectionEnd
'''


def resolve_makensis(argument):
    if argument:
        return str(argument), {}
    bundled = Path(os.environ.get("HAYATE_NSIS_ROOT") or os.environ.get("KAZE_NSIS_ROOT")
                   or ROOT / ".build-tools" / "nsis" / "usr")
    if (bundled / "bin" / "makensis").is_file():
        return str(bundled / "bin" / "makensis"), {
            "NSISDIR": str(bundled / "share" / "nsis"),
        }
    system = shutil.which("makensis")
    if system:
        return system, {}
    raise SystemExit(
        "makensis was not found; run packaging/install-build-tools.sh to install NSIS with amd64 stubs"
    )


def nsis_directory(makensis, environment):
    output = run(
        makensis,
        "-HDRINFO",
        capture_output=True,
        env=dict(os.environ, **environment),
    ).stdout
    match = re.search(r"NSISDIR=([^,\s]+)", output)
    if not match:
        raise SystemExit("could not determine the NSIS data directory")
    return Path(match.group(1).strip())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--msys-prefix", type=Path, required=True)
    parser.add_argument("--package-manifest", type=Path)
    parser.add_argument("--licenses-output", type=Path, help="copy the bundled notices to this new directory")
    parser.add_argument("--objdump", default="x86_64-w64-mingw32-objdump")
    parser.add_argument("--cc", default="x86_64-w64-mingw32-gcc")
    parser.add_argument("--windres", default="x86_64-w64-mingw32-windres")
    parser.add_argument("--makensis")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    output = args.output.resolve()
    makensis, environment = resolve_makensis(args.makensis)
    nsis = nsis_directory(makensis, environment)
    if not (nsis / "Stubs" / "zlib-amd64-unicode").is_file():
        raise SystemExit(
            "the selected NSIS has no amd64-unicode stub; "
            "run packaging/install-build-tools.sh or pass a newer --makensis"
        )
    with TemporaryDirectory(prefix="hayate-windows-stage-") as temporary:
        root = Path(temporary)
        setup = build_setup(args.cc, args.windres, root)
        if list(dependencies(setup, args.msys_prefix, args.objdump, [])):
            raise ValueError("The setup window must depend only on Windows system DLLs")
        payload = root / "payload"
        stage(args.binary.resolve(), args.msys_prefix.resolve(), payload, args.objdump, args.package_manifest)
        # Browser-side helper; never add it to the page sandbox runtime list.
        media = payload / "bin/hayate-media-capture.exe"
        run(args.cc, "-Os", "-static", "-Wall", "-Wextra", "-Werror",
            ROOT / "packaging/media-capture.c", "-o", media,
            "-lmf", "-lmfplat", "-lmfreadwrite", "-lmfuuid", "-lole32", "-luuid", "-lgdi32", "-luser32")
        if list(dependencies(media, args.msys_prefix, args.objdump, [])):
            raise ValueError("The media capture helper must use only Windows system DLLs")
        codec = payload / "bin/hayate-media-codec.exe"
        run(args.cc, "-Os", "-static", "-Wall", "-Wextra", "-Werror",
            ROOT / "packaging/media-codec.c", "-o", codec,
            "-lmf", "-lmfplat", "-lmfuuid", "-lole32", "-luuid", "-ladvapi32")
        if list(dependencies(codec, args.msys_prefix, args.objdump, [])):
            raise ValueError("The media codec must use only Windows system DLLs")
        nsis_notice = nsis.parent / "doc/nsis/copyright"
        if nsis_notice.is_file():
            shutil.copyfile(nsis_notice, payload / "licenses/NSIS.txt")
        elif os.environ.get("KAZE_PUBLIC_RELEASE") == "1":
            raise ValueError("Missing copyright notice for the NSIS installer runtime")
        if args.licenses_output:
            shutil.copytree(payload / "licenses", args.licenses_output)
        if os.environ.get("KAZE_PUBLIC_RELEASE") == "1":
            run("gitleaks", "dir", "--no-banner", "--redact=100", payload)
        script = root / "install.nsi"
        backend = root / "HayatePayload.exe"
        script.write_text(installer_script(payload, backend), encoding="utf-8-sig")
        run(makensis, "-V2", script, env=dict(os.environ, **environment))
        staged = root / "installer.exe"
        script.write_text(launcher_script(setup, backend, staged), encoding="utf-8-sig")
        run(makensis, "-V2", script, env=dict(os.environ, **environment))
        with TemporaryDirectory(prefix=".hayate-windows-", dir=output.parent) as destination:
            candidate = Path(destination) / output.name
            shutil.copy2(staged, candidate)
            os.replace(candidate, output)


if __name__ == "__main__":
    main()

"""Isolated tests; no network, privilege escalation, or live service access.
Run: python3 -m unittest discover -s site/tests -v
"""
import hashlib
import io
import os
import re
from pathlib import Path
import shlex
import shutil
import subprocess
import tarfile
import tempfile
import unittest

INSTALL = Path(__file__).resolve().parents[1] / "public/install"


class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.home = self.root / "home"
        self.home.mkdir()
        self.room = self.root / "room"
        self.room.mkdir()
        self.unit = self.root / "hotline.service"
        self.binary = self.root / "hotline"
        self.applications = self.root / "Applications"
        self.applications.mkdir()
        self.log = self.root / "actions"
        # Fail closed if a test reaches installation or networking by mistake.
        for command in ("sudo", "runuser", "systemctl", "install", "curl", "apt-get", "dnf", "zypper", "useradd"):
            self.stub(command, 'echo "UNEXPECTED command" >&2; exit 99')
        self.stub("dpkg-query", "exit 1")
        self.stub("dpkg", 'echo "Status: install ok installed"')
        self.stub("rpm", 'echo "package hotline is not installed"; exit 1')
        self.stub("uname", 'case "$1" in -s) echo Linux;; -m) echo x86_64;; esac')
        # ss is there and sees nothing listening unless a test says otherwise.
        self.stub("ss", "exit 0")
        source = INSTALL.read_text().removesuffix('main "$@"\n')
        self.assertNotIn('\nmain "$@"', source)
        source = source.replace("$HOME/Applications", "__HOME_APPS__")
        source = source.replace("/Applications", str(self.applications))
        source = source.replace("__HOME_APPS__", "$HOME/Applications")
        source = source.replace("/usr/libexec/PlistBuddy", str(self.bin / "PlistBuddy"))
        source = source.replace("/proc/", str(self.root / "proc") + "/")
        source = source.replace("/run/systemd/system/", str(self.root / "run") + "/")
        source = source.replace("LETSENCRYPT=/etc/letsencrypt", f"LETSENCRYPT={self.root / 'letsencrypt'}")
        self.source = self.root / "functions.sh"
        self.source.write_text(source)

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def server_install(self, version="0.25.0", supports_version=True, mark=False):
        self.unit.touch()
        self.binary.write_text("#!/bin/sh\n" + (f"echo 'hotline {version}'\n" if supports_version else "exit 2\n")
                               + ("# hotline/clears-ambient-capabilities/1\n" if mark else ""))
        self.binary.chmod(0o755)

    # The unit as systemd has it loaded, as systemctl show answers as root: the
    # unit file as it is, run from the binary at $BINARY, with no drop-in and
    # nothing waiting for daemon-reload, unless a test sets SYSTEMD_FAILS,
    # SYSTEMD_LOAD, SYSTEMD_FRAGMENT, SYSTEMD_DROPINS, SYSTEMD_AMBIENT, SYSTEMD_EXEC,
    # SYSTEMD_PATH, SYSTEMD_USER or SYSTEMD_RELOAD. As systemd v257 does (service.c:914,
    # unit.c:1384-1397), it shows no ExecStart and no drop-in, nor what a drop-in sets,
    # for a unit with no file of its own: SYSTEMD_ORPHAN_USER is a User= drop-in that
    # shows only once $UNIT is there.
    SYSTEMD = """systemd_show() {
    case "$*" in
        "show -p LoadState,FragmentPath,DropInPaths,AmbientCapabilities,ExecStart,User,NeedDaemonReload hotline")
            [ -z "${SYSTEMD_FAILS-}" ] || return 1
            loaded=not-found fragment= dropins= user=
            if [ -f "$UNIT" ]; then
                loaded=loaded fragment=$UNIT user=${SYSTEMD_ORPHAN_USER:-$(sed -n 's/^User=//p' "$UNIT")}
                dropins=${SYSTEMD_ORPHAN_USER:+/etc/systemd/system/hotline.service.d/user.conf}
            fi
            echo "LoadState=${SYSTEMD_LOAD-$loaded}"
            echo "FragmentPath=${SYSTEMD_FRAGMENT-$fragment}"
            echo "DropInPaths=${SYSTEMD_DROPINS-$dropins}"
            echo "AmbientCapabilities=${SYSTEMD_AMBIENT-$(sed -n 's/^ *AmbientCapabilities *= *//p' "$UNIT" 2>/dev/null)}"
            [ "${SYSTEMD_LOAD-$loaded}" = not-found ] ||
                echo "ExecStart={ path=${SYSTEMD_PATH-$BINARY} ; argv[]=${SYSTEMD_EXEC-$(sed -n 's/^ExecStart=//p' "$UNIT" 2>/dev/null)} ; ignore_errors=no ; start_time=[n/a] ; stop_time=[n/a] ; pid=0 ; code=(null) ; status=0/0 }"
            echo "User=${SYSTEMD_USER-$user}"
            echo "NeedDaemonReload=${SYSTEMD_RELOAD:-no}"
            ;;
        *) command systemctl "$@" ;;
    esac
}
systemctl() { systemd_show "$@"; }
"""
    # How each fake as_root passes systemctl show on to the fake systemd above, and
    # copies, moves and removes files in the scratch root as well as logging them.
    SHOW = ('systemctl) [ "$2" != show ] || { "$@"; return; }; echo "$*" >>"$LOG" ;;\n'
            '        cp | mv | rm) echo "$*" >>"$LOG"; "$@" ;;')

    def run_shell(self, body, success=True, path=None):
        q = shlex.quote
        prelude = f'''set -eu
. {q(str(self.source))}
UNIT={q(str(self.unit))}
BINARY={q(str(self.binary))}
ROOM={q(str(self.room))}
LOG={q(str(self.log))}
has_tty() {{ return 1; }}
ask() {{ echo PROMPT >>"$LOG"; answer=N; }}
server() {{ echo INSTALL >>"$LOG"; }}
desktop_linux() {{ echo INSTALL >>"$LOG"; }}
desktop_macos() {{ echo INSTALL >>"$LOG"; }}
'''
        result = subprocess.run(["sh", "-c", prelude + body], text=True, capture_output=True,
                                env={**os.environ, "HOME": str(self.home), "PATH": path or f"{self.bin}:/usr/bin:/bin"}, timeout=10)
        if success:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def actions(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def test_server_same_version_does_not_prompt_or_install_even_with_yes(self):
        self.server_install("0.26.0")
        out = self.run_shell('has_tty() { return 0; }; main --server --version 0.26.0 --yes')
        self.assertIn("Hotline 0.26.0 is installed; 0.26.0 is available", out)
        self.assertEqual(self.actions(), [])

    def test_server_binary_without_unit_is_detected(self):
        self.server_install("0.26.0")
        self.unit.unlink()
        self.run_shell('main --server --version 0.26.0')
        self.assertEqual(self.actions(), [])

    def test_unit_without_binary_is_unknown(self):
        self.unit.touch()
        out = self.run_shell('main --server --version 0.26.0')
        self.assertIn("Hotline unknown is installed", out)
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_old_server_without_version_and_stale_door_is_unknown(self):
        self.server_install(supports_version=False)
        (self.room / "door.json").write_text('{"version":"0.26.0", "pid":99999999}')
        out = self.run_shell('main --server --version 0.26.0')
        self.assertIn("Hotline unknown is installed", out)
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_old_running_binary_uses_matching_door_metadata(self):
        # Model Linux's /proc executable link without depending on the test host.
        # The installer's -ef check still compares real filesystem identities.
        self.server_install(supports_version=False)
        running = self.root / "proc/12345/exe"
        running.parent.mkdir(parents=True)
        running.symlink_to(self.binary)
        (self.room / "door.json").write_text('{"version":"0.26.0", "pid":12345}')
        out = self.run_shell('main --server --version 0.26.0')
        self.assertIn("Hotline 0.26.0 is installed", out)
        self.assertEqual(self.actions(), [])
        # A replaced binary must not inherit the still-running process's version.
        old_binary = self.root / "hotline.old"
        self.binary.rename(old_binary)
        running.unlink()
        running.symlink_to(old_binary)
        self.server_install(supports_version=False)
        out = self.run_shell('main --server --version 0.26.0')
        self.assertIn("Hotline unknown is installed", out)
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_force_reaches_apt_reinstall(self):
        self.stub("dpkg-query", "echo 'install ok installed 0.26.0'")
        # The host's own arch and dpkg are not a Debian x86_64 box everywhere CI runs (macOS).
        self.stub("dpkg", "exit 0")
        self.stub("arch", "echo x86_64")
        source = INSTALL.read_text()
        desktop = source[source.index("desktop_linux() {"):source.index("# The address this host")]
        self.run_shell(desktop + '''
asset() { touch "$work/$1"; }
as_root() { printf '%s\\n' "$*" >>"$LOG"; }
main --version 0.26.0 --force --yes
''')
        self.assertTrue(any("apt-get install --reinstall -y" in action for action in self.actions()))

    # The package managers the installer looks for; a test machine has only
    # the ones it stubs, whatever the host runs on (Ubuntu CI has apt-get in
    # /usr/bin, a Mac none).
    MANAGERS = ("apt-get", "apt", "apt-cache", "dpkg", "dnf", "yum", "zypper", "rpm", "snap", "certbot")

    def system_without_managers(self):
        """The host's /usr/bin and /bin, linked into one folder, without any package manager."""
        folder = self.root / "system"
        if not folder.exists():
            folder.mkdir()
            for source in (Path("/usr/bin"), Path("/bin")):
                for tool in source.iterdir():
                    link = folder / tool.name
                    if tool.name not in self.MANAGERS and not link.exists():
                        link.symlink_to(tool)
        return folder

    def desktop_on(self, machine, managers):
        """The real desktop_linux on a stubbed machine; returns the packages it asked for and installed."""
        self.stub("uname", f'case "$1" in -s) echo Linux;; -m) echo {machine};; esac')
        for manager in self.MANAGERS:
            (self.bin / manager).unlink(missing_ok=True)
        for manager in managers:
            self.stub(manager, "exit 0")
        source = INSTALL.read_text()
        desktop = source[source.index("desktop_linux() {"):source.index("# The address this host")]
        out = self.run_shell(desktop + '''
asset() { echo "ASSET $1" >>"$LOG"; touch "$work/$1"; }
as_root() { printf '%s\\n' "$*" >>"$LOG"; }
install() { echo "COPY $*" >>"$LOG"; }
sha256() { echo fixture; }
work=$(mktemp -d)
version=0.48.0 force= current=
desktop_linux
''', success=machine != "riscv64", path=f"{self.bin}:{self.system_without_managers()}")
        return out, self.actions()

    def test_arm_linux_desktop_installs_its_own_architecture(self):
        for managers, package in [(("apt-get", "dpkg"), "deb"), (("dnf",), "rpm"), (("zypper",), "rpm"), ((), "AppImage")]:
            with self.subTest(package=package, managers=managers):
                self.log.unlink(missing_ok=True)
                _, actions = self.desktop_on("aarch64", managers)
                self.assertIn(f"ASSET hotline_0.48.0_linux_aarch64.{package}", actions)
                self.assertTrue(any(f"hotline_0.48.0_linux_aarch64.{package}" in a for a in actions if not a.startswith("ASSET")), actions)
                self.assertFalse(any("x86_64" in a for a in actions), actions)

    def test_x86_linux_desktop_still_installs_x86_packages(self):
        _, actions = self.desktop_on("x86_64", ("apt-get", "dpkg"))
        self.assertIn("ASSET hotline_0.48.0_linux_x86_64.deb", actions)

    def test_unknown_linux_architecture_is_refused_before_any_download(self):
        out, actions = self.desktop_on("riscv64", ("apt-get", "dpkg"))
        self.assertIn("no Hotline build for riscv64", out)
        self.assertEqual(actions, [])

    def test_terminal_default_no_declines(self):
        self.server_install()
        self.run_shell('has_tty() { return 0; }; main --server --version 0.26.0')
        self.assertEqual(self.actions(), ["PROMPT"])

    def test_terminal_yes_accepts(self):
        self.server_install()
        self.run_shell('has_tty() { return 0; }; ask() { answer=y; }; main --server --version 0.26.0')
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_yes_bypasses_prompt(self):
        self.server_install()
        self.run_shell('has_tty() { return 0; }; main --server --version 0.26.0 --yes')
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_no_terminal_upgrades_without_prompt(self):
        self.server_install()
        self.run_shell('main --server --version 0.26.0')
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_force_reinstalls_but_does_not_imply_yes(self):
        self.server_install("0.26.0")
        self.run_shell('has_tty() { return 0; }; main --server --version 0.26.0 --force')
        self.assertEqual(self.actions(), ["PROMPT"])
        self.log.unlink()
        self.run_shell('has_tty() { return 0; }; main --server --version 0.26.0 --force --yes')
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_fresh_interactive_install_proceeds_without_prompt(self):
        out = self.run_shell('has_tty() { return 0; }; main --version 0.26.0')
        self.assertIn("Hotline 0.26.0 is available.", out)
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_debian_metadata_normalizes_packaging_version(self):
        self.stub("dpkg-query", "echo 'install ok installed 1:0.26.0-1'")
        out = self.run_shell('main --version v0.26.0')
        self.assertIn("Hotline 0.26.0 is installed", out)
        self.assertEqual(self.actions(), [])

    def test_rpm_detection(self):
        self.stub("rpm", "echo 0.26.0")
        self.run_shell('main --version 0.26.0')
        self.assertEqual(self.actions(), [])

    def test_uninstalled_rpm_is_not_detected(self):
        out = self.run_shell('main --version 0.26.0')
        self.assertNotIn("is installed;", out)
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_appimage_unknown_then_recorded_version(self):
        app = self.home / ".local/bin/Hotline.AppImage"
        app.parent.mkdir(parents=True)
        app.touch()
        out = self.run_shell('main --version 0.26.0')
        self.assertIn("Hotline unknown is installed", out)
        self.log.unlink()
        app.with_suffix(".AppImage.version").write_text(f"0.26.0\n{hashlib.sha256(app.read_bytes()).hexdigest()}\n")
        self.run_shell('main --version 0.26.0')
        self.assertEqual(self.actions(), [])

    def test_appimage_replaced_by_desktop_updater_ignores_stale_marker(self):
        app = self.home / ".local/bin/Hotline.AppImage"
        app.parent.mkdir(parents=True)
        app.write_bytes(b"old app")
        app.with_suffix(".AppImage.version").write_text(f"0.26.0\n{hashlib.sha256(app.read_bytes()).hexdigest()}\n")
        app.write_bytes(b"updated app")
        out = self.run_shell('main --version 0.26.0')
        self.assertIn("Hotline unknown is installed", out)
        self.assertEqual(self.actions(), ["INSTALL"])

    def test_macos_bundle_version(self):
        self.stub("uname", "echo Darwin")
        self.stub("PlistBuddy", "echo 0.26.0")
        (self.applications / "Hotline.app").mkdir()
        self.run_shell('main --version 0.26.0')
        self.assertEqual(self.actions(), [])

    def test_macos_per_user_bundle_version(self):
        self.stub("uname", "echo Darwin")
        self.stub("PlistBuddy", "echo 0.26.0")
        (self.home / "Applications/Hotline.app").mkdir(parents=True)
        self.run_shell('main --version 0.26.0')
        self.assertEqual(self.actions(), [])

    def test_invalid_options_or_version_cannot_install(self):
        for options in ('--wat', '--version ../bad', '--listen localhost:1234 --version 0.26.0'):
            self.run_shell('main ' + options, success=False)
        self.assertEqual(self.actions(), [])

    def test_latest_release_lookup(self):
        self.stub("dpkg-query", "echo 'install ok installed 0.26.0'")
        self.run_shell('fetch() { printf \'  "version": "0.26.0",\\n\' >"$2"; }; main')
        self.assertEqual(self.actions(), [])

    def track_install(self, options, version, success=True):
        return self.run_shell(f'''
fetch() {{ echo "$1" >&2; printf '  "version": "{version}",\\n' >"$2"; }}
main --server {options}
''', success=success)

    def test_server_tracks_choose_the_desktop_feeds(self):
        self.server_install('0.53.0-beta.2')
        out = self.track_install('--track beta --relay', '0.53.0-beta.10')
        self.assertIn('https://raw.githubusercontent.com/1Broseidon/hotline/update-tracks/beta.json', out)
        self.assertIn('0.53.0-beta.10 is available', out)
        for options in ('', '--track=stable'):
            out = self.track_install(options, '0.53.0')
            self.assertIn('/releases/latest/download/latest.json', out)
        self.track_install('--track=beta', '0.53.0')
        self.assertEqual(self.actions(), ['INSTALL'] * 4)

    def test_track_cannot_downgrade_even_with_force(self):
        for current, options, offered in (
            ('0.53.0-beta.10', '', '0.52.1'),
            ('0.53.0-beta.10', '--track beta', '0.53.0-beta.2'),
            ('0.53.0', '--track beta', '0.53.0-beta.11'),
        ):
            self.server_install(current)
            out = self.track_install(options + ' --yes --force', offered, success=False)
            self.assertIn('would downgrade', out)
        self.assertEqual(self.actions(), [])
        self.run_shell('main --server --version 0.52.1')
        self.assertEqual(self.actions(), ['INSTALL'])

    def test_track_rejects_bad_inputs_and_never_falls_back(self):
        for args in ('--track beta', '--server --track nightly', '--server --track',
                     '--server --track beta --version 0.53.0', '--server --track=beta --track stable'):
            self.assertIn('--track', self.run_shell('main ' + args, success=False))
        for options, version in (('', '0.53.0-beta.1'), ('--track beta', '0.53.0-rc.1'),
                                 ('--track beta', '0.53.0-beta.0'), ('--track beta', '')):
            self.track_install(options, version, success=False)
        self.run_shell('fetch() { fail unavailable; }; main --server --track beta', success=False)
        self.assertEqual(self.actions(), [])

    def test_asset_checksum_and_real_server_tar_layout(self):
        self.server_install()
        directory = "hotline-server_0.26.0_linux_x86_64"
        archive = self.root / (directory + ".tar.gz")
        with tarfile.open(archive, "w:gz") as tar:
            for name in ("hotline", "hotline.service"):
                data = b"test fixture\n"
                entry = tarfile.TarInfo(f"{directory}/{name}")
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
        checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
        checksums = self.root / "checksums.txt"
        checksums.write_text(f"{checksum}  {archive.name}\n")
        # Reload the actual server function; privileged calls remain stubs.
        source = INSTALL.read_text()
        server = source[source.index("server() {"):source.index("\nmain() {")]
        body = server + f'''
fetch() {{ cp {shlex.quote(str(self.root))}/"${{1##*/}}" "$2"; }}
id() {{ echo 0; }}
as_root() {{
    if [ "$1" = install ]; then [ -f "$4" ] || exit 95; fi
    if [ "$1 $2" = "systemctl show" ]; then "$@"; return; fi
    printf '%s\\n' "$*" >>"$LOG"
}}
as_desk() {{ return 0; }}
owns_port() {{ return 0; }}
{self.SYSTEMD}
SYSTEMD_EXEC="/usr/local/bin/hotline serve --store file --listen 10.0.0.5:9443" SYSTEMD_USER=hotline
main --server --version 0.26.0 --yes

'''
        out = self.run_shell(body)
        self.assertIn(archive.name, out)
        self.assertIn("sudo hotline update", out)
        self.assertTrue(any(directory + "/hotline" in action for action in self.actions()))
        self.log.unlink()
        checksums.write_text(f"{'0' * 64}  {archive.name}\n")
        out = self.run_shell(body, success=False)
        self.assertIn("does not match its checksum", out)
        self.assertEqual(self.actions(), [])

    # -- the Mac app is Hotline's before it is installed -------------------------

    def mac_install(self, team="F3E8V88BVB", verify=0, requirement=0, notarized=0):
        """Runs the real desktop_macos on a release whose checksum matches, as a
        swapped release's would, with codesign and spctl answering as told."""
        (self.applications / "Hotline.app").mkdir()
        (self.applications / "Hotline.app/old").write_text("the installed app\n")
        stage = self.root / "stage"
        (stage / "Hotline.app/Contents").mkdir(parents=True)
        (stage / "Hotline.app/Contents/new").write_text("the release's app\n")
        archive = self.root / "hotline_0.50.0_macos_aarch64.app.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(stage / "Hotline.app", arcname="Hotline.app")
        (self.root / "checksums.txt").write_text(f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {archive.name}\n")
        self.stub("uname", 'case "$1" in -s) echo Darwin;; -m) echo arm64;; esac')
        self.stub("sysctl", "exit 1")
        self.stub("PlistBuddy", "echo 0.49.2")
        self.stub("xattr", 'echo "UNEXPECTED xattr" >&2; exit 99')
        log = shlex.quote(str(self.log))
        self.stub("codesign", f'''echo "codesign $*" >>{log}
case "$*" in
    -dv*) echo "TeamIdentifier={team}" >&2 ;;
    *-R=*) exit {requirement} ;;
    *) exit {verify} ;;
esac''')
        self.stub("spctl", f'echo "spctl $*" >>{log}; exit {notarized}')
        source = self.source.read_text()
        real = source[source.index("TEAM="):source.index("\ndesktop_linux() {")]
        body = real + f'''
fetch() {{ cp {shlex.quote(str(self.root))}/"${{1##*/}}" "$2"; }}
main --version 0.50.0 --yes
'''
        return self.run_shell(body, success=False if verify or requirement or notarized or team != "F3E8V88BVB" else True)

    def test_a_mac_app_signed_and_notarized_by_hotline_is_installed_and_gatekeeper_stays_on(self):
        self.mac_install()
        self.assertTrue((self.applications / "Hotline.app/Contents/new").exists())
        self.assertFalse((self.applications / "Hotline.app/old").exists())
        checks = self.actions()
        self.assertTrue(any(a.startswith("codesign --verify --deep --strict") for a in checks), checks)
        self.assertTrue(any('leaf[subject.OU] = "F3E8V88BVB"' in a for a in checks), checks)
        self.assertTrue(any(a.startswith("spctl -a -t exec") for a in checks), checks)
        self.assertNotIn("quarantine", INSTALL.read_text())

    def test_a_mac_app_hotline_did_not_sign_is_refused_and_the_installed_one_is_untouched(self):
        cases = [
            ({"verify": 1}, "is not validly signed"),
            ({"team": "not set"}, "is not signed by Hotline's team (F3E8V88BVB)"),
            ({"team": "ABCDE12345"}, "is signed by team ABCDE12345, not Hotline's (F3E8V88BVB)"),
            ({"requirement": 1}, "is not signed with Hotline's Developer ID"),
            ({"notarized": 3}, "is not notarized by Apple"),
        ]
        for answers, message in cases:
            with self.subTest(**answers):
                out = self.mac_install(**answers)
                self.assertIn(message, out)
                self.assertIn("nothing was installed", out)
                self.assertEqual((self.applications / "Hotline.app/old").read_text(), "the installed app\n")
                self.assertFalse((self.applications / "Hotline.app/Contents").exists())
                for path in (self.applications / "Hotline.app", self.root / "stage", self.log):
                    if path.is_dir():
                        shutil.rmtree(path)
                    elif path.exists():
                        path.unlink()

    def test_desk_commands_run_as_the_units_user(self):
        # $desk, the user systemd was read to run the desk as, and no other.
        self.stub("sudo", f'echo "sudo $*" >>{shlex.quote(str(self.log))}')
        self.run_shell('desk=agent; as_desk hotline status')
        self.assertEqual(self.actions(), [f"sudo -u agent env HOTLINE_DATA_DIR={self.room} hotline status"])

    # -- which user runs the desk (BRO-139) ------------------------------------

    def pick(self, run_as="", sudo_user="", me="root", people=(), success=True, before=""):
        """pick_user as `me`, on a machine whose passwd lists `people` (name, uid, shell, home)."""
        passwd = "\n".join(f"{name}:x:{uid}:{uid}::{home}:{shell}" for name, uid, shell, home in people)
        return self.run_shell(f'''
id() {{
    case "$*" in
        -u) [ {shlex.quote(me)} = root ] && echo 0 || echo 1001 ;;
        -un) echo {shlex.quote(me)} ;;
        "-u agent" | "-u bob" | "-u carol") echo 1001 ;;
        *) return 1 ;;
    esac
}}
getent() {{ printf '%s\\n' {shlex.quote(passwd)}; }}
{before}run_as={shlex.quote(run_as)}
{f"SUDO_USER={shlex.quote(sudo_user)}" if sudo_user else "unset SUDO_USER"}
pick_user
echo "$run_user"
''', success=success).strip()

    def person(self, name, uid=1001, shell="/bin/bash", home=None):
        if home is None:
            home = self.root / "people" / name
            home.mkdir(parents=True, exist_ok=True)
        return (name, uid, shell, str(home))

    def test_the_desk_runs_as_whoever_installed_it_unless_told_otherwise(self):
        self.assertEqual(self.pick(sudo_user="agent"), "agent")
        self.assertEqual(self.pick(me="agent"), "agent")
        self.assertEqual(self.pick(run_as="bob", sudo_user="agent"), "bob")
        self.assertEqual(self.pick(run_as="bob", me="agent"), "bob")

    def test_root_alone_runs_the_desk_as_the_one_person_here(self):
        self.assertEqual(self.pick(people=[self.person("agent")]), "agent")
        self.assertEqual(self.pick(sudo_user="root", people=[self.person("agent")]), "agent")
        # Accounts nobody logs in to are not people.
        system = [
            ("daemon", 1, "/usr/sbin/nologin", "/usr/sbin"),
            ("nobody", 65534, "/bin/sh", "/nonexistent"),
            self.person("svc", shell="/usr/sbin/nologin"),
            self.person("off", shell="/bin/false"),
            self.person("gone", home=self.root / "no-such-home"),
        ]
        self.assertEqual(self.pick(people=system + [self.person("agent")]), "agent")
        self.assertEqual(self.pick(people=system), "")

    def test_the_service_account_is_there_for_anyone_who_names_it_and_for_root_among_several(self):
        self.assertEqual(self.pick(), "")
        self.assertEqual(self.pick(people=[self.person("agent"), self.person("bob")]), "")
        self.assertEqual(self.pick(sudo_user="hotline"), "")
        self.assertEqual(self.pick(run_as="hotline", sudo_user="agent"), "")
        self.assertEqual(self.pick(run_as="hotline", people=[self.person("agent")]), "")

    def test_a_chosen_account_with_passwordless_sudo_is_warned_about_and_the_service_account_offered(self):
        self.stub("sudo", 'echo "    (ALL : ALL) NOPASSWD: ALL"')
        # Nobody to ask: the warning, and the account stays.
        out = self.pick(sudo_user="agent")
        self.assertIn("Warning: agent can use sudo without a password, so a teammate given the whole machine, or one run by Claude Code, Codex or Cursor, can become root on this machine.", out)
        self.assertTrue(out.endswith("\nagent"), out)
        self.assertNotIn("PROMPT", self.actions())
        # At a terminal the service account is offered, and no keeps the account.
        tty = 'has_tty() { return 0; }; ask() { echo "PROMPT $1" >>"$LOG"; answer=%s; }\n'
        for me, sudo_user, people in (("root", "agent", ()), ("agent", "", ()), ("root", "", [self.person("agent")])):
            self.assertTrue(self.pick(me=me, sudo_user=sudo_user, people=people, before=tty % "y").endswith("machine."))
            self.assertTrue(self.pick(me=me, sudo_user=sudo_user, people=people, before=tty % "n").endswith("\nagent"))
        self.assertEqual(len([a for a in self.actions() if a.startswith("PROMPT Run the desk as a separate hotline service account")]), 6)
        # A user the person named is theirs to choose, and an account that needs its password is not warned about.
        self.assertEqual(self.pick(run_as="agent", before=tty % "y"), "agent")
        self.stub("sudo", "exit 1")
        self.assertEqual(self.pick(sudo_user="agent", before=tty % "y"), "agent")

    def test_a_user_that_cannot_run_the_desk_is_refused(self):
        self.assertIn("does not run as root", self.pick(run_as="root", success=False))
        self.assertIn("no user ghost", self.pick(run_as="ghost", success=False))
        self.assertIn("is not a user name", self.pick(run_as="a;b", success=False))
        self.assertIn("is not a user name", self.pick(run_as="-x", success=False))

    def test_the_unit_is_pointed_at_the_users_account_and_nothing_else_moves(self):
        packaged = (INSTALL.parents[2] / "packaging/hotline.service").read_text()
        self.unit.write_text(packaged)
        self.run_shell('run_unit_as agent staff /home/agent "$UNIT"')
        lines = set(self.unit.read_text().splitlines())
        for line in (
            "User=agent",
            "Group=staff",
            "Environment=HOME=/home/agent",
            "Environment=PATH=/home/agent/.local/bin:/home/agent/.npm-global/bin:/usr/local/bin:/usr/bin:/bin",
        ):
            self.assertIn(line, lines)
        for unchanged in ("Environment=HOTLINE_DATA_DIR=/var/lib/hotline/room", "UMask=0077", "Type=exec"):
            self.assertIn(unchanged, lines)
        self.assertEqual([line for line in packaged.splitlines() if line.startswith("ExecStart=")],
                         [line for line in self.unit.read_text().splitlines() if line.startswith("ExecStart=")])
        self.assertNotIn("User=hotline", lines)

    def test_a_unit_that_cannot_be_pointed_at_the_user_is_an_error(self):
        self.unit.write_text("[Service]\nUser=hotline\nEnvironment=HOME=/var/lib/hotline\n")
        out = self.run_shell('run_unit_as agent agent /home/agent "$UNIT"', success=False)
        self.assertIn("could not set Group=agent", out)

    PACKAGING = INSTALL.parents[2] / "packaging"

    # The first release here whose binary carries the mark, and the mark itself
    # (crates/hotline-cli/src/ambient.rs). Only such a release is given a port
    # below 1024 or --tls letsencrypt.
    CLEARS = "0.53.0-beta.8"
    MARK = b"hotline/clears-ambient-capabilities/1"

    @staticmethod
    def carries_mark(version):
        """Whether the fake binary of `version` carries the mark: CLEARS and later."""
        numbers, _, beta = version.partition("-beta.")
        return (*map(int, numbers.split(".")), int(beta) if beta else float("inf")) >= (0, 53, 0, 8)

    def server_run(self, args, sudo_user=None, unit_exists=False, hotline_exists=False, success=True, home=None, alone=False,
                   installed_unit="hotline.service", before="", version="0.53.0-beta.7", yes=True, mark=None):
        """The real server() over a real archive, with privileged commands logged instead of run. Its
        release by default has no mark but serves a renewed certificate without a restart.
        `yes` passes --yes, which with a terminal still asks nothing a person must consent to.
        The archive's binary carries the mark when `mark` says so, else when `version` is CLEARS or later."""
        if mark is None:
            mark = self.carries_mark(version)
        binary = b"\x7fELF binary\n" + (b"\0" + self.MARK + b"\0" if mark else b"") + b"\n"
        directory = f"hotline-server_{version}_linux_x86_64"
        archive = self.root / (directory + ".tar.gz")
        with tarfile.open(archive, "w:gz") as tar:
            for name, data in (("hotline", binary), ("hotline-browser", b"helper\n"),
                               ("hotline.service", (self.PACKAGING / "hotline.service").read_bytes()),
                               ("hotline-relay.service", (self.PACKAGING / "hotline-relay.service").read_bytes())):
                entry = tarfile.TarInfo(f"{directory}/{name}")
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
        (self.root / "checksums.txt").write_text(f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {archive.name}\n")
        if unit_exists:
            # An installed server has its binary too.
            if not self.binary.exists():
                self.server_install()
            self.unit.write_bytes((self.PACKAGING / installed_unit).read_bytes())
        source = INSTALL.read_text()
        server = source[source.index("server() {"):source.index("\nmain() {")]
        agent_home = self.home if home is None else home
        return self.run_shell(server + f'''
fetch() {{ cp {shlex.quote(str(self.root))}/"${{1##*/}}" "$2"; }}
id() {{
    case "$1" in
        -u) if [ -n "${{2:-}}" ]; then case "$2" in agent) echo 1001 ;; *) return 1 ;; esac; else echo 0; fi ;;
        -gn) echo agentgroup ;;
        hotline) {"return 0" if hotline_exists else "return 1"} ;;
    esac
}}
getent() {{ {"" if alone else '[ -n "${2:-}" ] &&'} echo "agent:x:1001:1001:Agent:{agent_home}:/bin/bash"; }}
as_root() {{
    case "$1" in
        sed) "$@" ;;
        {self.SHOW}
        install) case "$*" in *" $UNIT") cp "$4" "$UNIT" ;; *" $BINARY") echo "$*" >>"$LOG"; cp "$4" "$BINARY" ;; *) echo "$*" >>"$LOG" ;; esac ;;
        *) echo "$*" >>"$LOG" ;;
    esac
}}
as_desk() {{ return 0; }}
owns_port() {{ return 0; }}
desk_user() {{ sed -n 's/^User=//p' "$UNIT"; }}
{self.SYSTEMD}
{f"SUDO_USER={shlex.quote(sudo_user)}" if sudo_user else "unset SUDO_USER"}
{before}
main --server --version {version} {"--yes" if yes else ""} {args}
''', success=success)

    LISTEN = "--listen 192.0.2.10:9443 --public-url https://desk.example:9443"

    def assert_runs_as_agent(self, out):
        actions = self.actions()
        self.assertIn("install -d -m 0755 /var/lib/hotline", actions)
        self.assertIn(f"install -d -o agent -g agentgroup -m 0700 {self.room}", actions)
        self.assertFalse([a for a in actions if a.startswith("useradd")], actions)
        unit = self.unit.read_text().splitlines()
        self.assertIn("User=agent", unit)
        self.assertIn("Group=agentgroup", unit)
        self.assertIn(f"Environment=HOME={self.home}", unit)
        self.assertIn("The desk will run as agent", out)
        # Connecting a model is said before pairing, and the pairing hint is the plain command.
        self.assertLess(out.index("Next, connect a model"), out.index("Then pair your iPhone with: hotline pair\n"))
        self.assertNotIn("sudo -u hotline -H bash", out)

    def test_a_first_server_install_can_run_the_desk_as_a_named_user(self):
        out = self.server_run(f"{self.LISTEN} --user agent")
        self.assert_runs_as_agent(out)

    def test_a_first_server_install_under_sudo_runs_the_desk_as_the_person_who_ran_it(self):
        out = self.server_run(self.LISTEN, sudo_user="agent")
        self.assert_runs_as_agent(out)

    def test_a_first_server_install_as_root_alone_runs_the_desk_as_the_one_person_here(self):
        out = self.server_run(self.LISTEN, alone=True)
        self.assert_runs_as_agent(out)
        self.assertIn("the only person's account here", out)

    def test_a_first_server_install_with_nobody_behind_it_is_as_it_was(self):
        for args, sudo_user in ((self.LISTEN, None), (self.LISTEN, "root"), (f"{self.LISTEN} --user hotline", "agent")):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            out = self.server_run(args, sudo_user=sudo_user)
            actions = self.actions()
            self.assertTrue(any(a.startswith("useradd --system --create-home --home-dir /var/lib/hotline") for a in actions), actions)
            self.assertFalse([a for a in actions if a.startswith("install -d")], actions)
            unit = self.unit.read_text().splitlines()
            self.assertIn("User=hotline", unit)
            self.assertIn("Environment=HOME=/var/lib/hotline", unit)
            self.assertNotIn("The desk will run as", out)
            self.assertIn("Then pair your iPhone with: hotline pair\n", out)
            self.assertIn("sudo -u hotline -H bash", out)
            self.assertIn("Environment=PATH=/var/lib/hotline/.local/bin:/var/lib/hotline/.npm-global/bin:/usr/local/bin:/usr/bin:/bin", unit)

    def test_an_installed_desk_keeps_its_user_however_it_is_upgraded(self):
        # sudo's name is no reason to move a room the desk already has.
        out = self.server_run("", sudo_user="agent", unit_exists=True, hotline_exists=True)
        self.assertFalse([a for a in self.actions() if a.startswith("install -d")], self.actions())
        self.assertIn("User=hotline", self.unit.read_text().splitlines())
        self.assertNotIn("The desk will run as", out)

    def test_naming_a_user_for_an_installed_desk_is_refused_before_anything_changes(self):
        out = self.server_run("--user agent", unit_exists=True, hotline_exists=True, success=False)
        self.assertIn("--user is for a first install", out)
        self.assertEqual(self.actions(), [])

    def test_a_named_user_needs_a_home_the_unit_can_carry(self):
        for home, complaint in (
            (self.root / "no-such-home", "does not exist"),
            ("", "has no home folder"),
            ("relative/home", "has no home folder"),
        ):
            out = self.server_run(f"{self.LISTEN} --user agent", success=False, home=home)
            self.assertIn(complaint, out)
            self.assertEqual(self.actions(), [])
        odd = self.root / "home|with pipe"
        odd.mkdir()
        out = self.server_run(f"{self.LISTEN} --user agent", success=False, home=odd)
        self.assertIn("characters the unit cannot carry", out)
        self.assertEqual(self.actions(), [])

    # -- a relay-only server (task-102) -----------------------------------------

    def exec_start(self):
        return [line for line in self.unit.read_text().splitlines() if line.startswith("ExecStart=")]

    def test_a_first_relay_install_installs_the_relay_unit_as_hotline_service(self):
        out = self.server_run(f"--relay {self.LISTEN}", sudo_user="agent")
        unit = self.unit.read_text().splitlines()
        self.assertIn("Description=Hotline relay", unit)
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file --capabilities relay "
            "--listen 192.0.2.10:9443 --public-url https://desk.example:9443"])
        # Nothing for agents: the service account, the system's PATH, no user's home.
        self.assertIn("User=hotline", unit)
        self.assertIn("Environment=PATH=/usr/local/bin:/usr/bin:/bin", unit)
        actions = self.actions()
        self.assertTrue(any(a.startswith("useradd --system --create-home --home-dir /var/lib/hotline") for a in actions), actions)
        self.assertFalse([a for a in actions if a.startswith("install -d")], actions)
        self.assertIn("systemctl restart hotline", actions)
        self.assertNotIn("The desk will run as", out)
        self.assertIn(f"sudo -u hotline HOTLINE_DATA_DIR={self.room} hotline pair --link", out)
        self.assertNotIn("sudo -u hotline -H bash", out)
        self.assertNotIn("connect a model", out)

    def test_a_first_install_without_relay_is_a_full_server(self):
        self.server_run(self.LISTEN)
        self.assertIn("Description=Hotline desk", self.unit.read_text().splitlines())
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file "
            "--listen 192.0.2.10:9443 --public-url https://desk.example:9443"])

    def test_a_relay_is_updated_as_a_relay_and_keeps_its_mode_with_a_new_address(self):
        out = self.server_run("--relay", unit_exists=True, hotline_exists=True, installed_unit="hotline-relay.service")
        self.assertIn("same room and pairings", out)
        self.assertIn("--capabilities relay ", self.exec_start()[0])
        self.server_run(f"--relay {self.LISTEN}", unit_exists=True, hotline_exists=True, installed_unit="hotline-relay.service")
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file --capabilities relay "
            "--listen 192.0.2.10:9443 --public-url https://desk.example:9443"])

    def test_a_rerun_never_changes_whether_the_server_is_a_relay(self):
        for args, installed, complaint in (
            ("", "hotline-relay.service", "runs only a relay; update it with --relay"),
            (self.LISTEN, "hotline-relay.service", "runs only a relay; update it with --relay"),
            ("--relay", "hotline.service", "runs agents, and --relay would leave them unreachable"),
        ):
            self.log.unlink(missing_ok=True)
            out = self.server_run(args, unit_exists=True, hotline_exists=True, installed_unit=installed, success=False)
            self.assertIn(complaint, out)
            self.assertEqual(self.actions(), [])
            self.assertEqual(self.unit.read_bytes(), (self.PACKAGING / installed).read_bytes())

    def test_a_relay_switched_to_agents_is_a_full_server_to_the_installer(self):
        relay = (self.PACKAGING / "hotline-relay.service").read_text()
        self.unit.write_text(relay)
        self.assertEqual(self.run_shell("unit_is_relay && echo relay || echo full").strip(), "relay")
        self.unit.write_text(relay.replace("--capabilities relay", "--capabilities agents,relay"))
        self.assertEqual(self.run_shell("unit_is_relay && echo relay || echo full").strip(), "full")

    def test_a_relay_takes_no_user(self):
        out = self.server_run("--relay --user agent", success=False)
        self.assertIn("leave out --user", out)
        self.assertEqual(self.actions(), [])

    # -- the teammates' browser (task-385) ------------------------------------

    BROWSER = ("env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "
               "libwebkit2gtk-4.1-0 xvfb fonts-wqy-microhei fonts-noto-color-emoji fonts-liberation2")

    def test_the_browser_helper_goes_beside_the_binary_and_its_packages_only_when_asked(self):
        self.server_run(self.LISTEN)
        actions = self.actions()
        self.assertTrue(any(a.endswith("hotline-browser /usr/local/bin/hotline-browser") for a in actions), actions)
        self.assertFalse([a for a in actions if "apt-get" in a], actions)
        self.log.unlink()
        self.unit.unlink()
        out = self.server_run(f"{self.LISTEN} --browser")
        actions = self.actions()
        self.assertIn("apt-get update -q", actions)
        self.assertIn(self.BROWSER, actions)
        # Installed before the desk starts, so its first boot finds them.
        self.assertLess(actions.index(self.BROWSER), next(i for i, a in enumerate(actions) if "systemctl restart hotline" in a))
        self.assertIn("Installing the browser's packages", out)

    def test_a_server_without_libdbus_gets_it_before_the_desk_starts(self):
        self.server_run(self.LISTEN)
        self.assertFalse([a for a in self.actions() if "libdbus" in a])
        self.log.unlink()
        self.unit.unlink()
        self.stub("dpkg", "exit 1")
        self.server_run(self.LISTEN)
        actions = self.actions()
        dbus = next(i for i, a in enumerate(actions) if a.endswith("apt-get install -y --no-install-recommends libdbus-1-3"))
        self.assertLess(dbus, next(i for i, a in enumerate(actions) if "systemctl restart hotline" in a))

    def test_an_installed_server_gets_the_browser_on_a_rerun_with_browser(self):
        self.server_run("--browser", unit_exists=True, hotline_exists=True)
        self.assertIn(self.BROWSER, self.actions())

    def test_an_up_to_date_server_gets_the_browser_on_a_rerun_with_browser_without_force(self):
        # The harness already puts uname and apt-get on PATH; a `command`
        # stub that calls `builtin` is bash-only and fails under dash.
        before = 'installed_version() { installed=1; current=0.53.0-beta.7; }; helper_missing() { return 1; }'
        out = self.server_run("--browser", unit_exists=True, hotline_exists=True, before=before)
        actions = self.actions()
        self.assertIn(self.BROWSER, actions)
        self.assertIn("systemctl restart hotline", actions)
        self.assertIn("The browser is added", out)
        self.assertFalse([a for a in actions if "/usr/local/bin/hotline " in a + " "], actions)

    def test_an_up_to_date_server_under_a_grant_gets_the_browser_but_its_older_desk_is_never_restarted(self):
        before = ('installed_version() { installed=1; current=0.53.0-beta.7; }; helper_missing() { return 1; }\n'
                  'SYSTEMD_AMBIENT=cap_net_bind_service\n')
        out = self.server_run("--browser", unit_exists=True, hotline_exists=True, before=before, success=False)
        self.assertIn(self.BROWSER, self.actions())
        self.assertIn("the browser is added, but the desk was not restarted, since systemd gives the desk "
                      "AmbientCapabilities=cap_net_bind_service", out)
        self.assertNotIn("systemctl restart hotline", self.actions())

    def test_an_up_to_date_server_missing_the_helper_is_reinstalled_with_browser(self):
        # Updated by an older `hotline update`, which replaced only `hotline`.
        before = 'installed_version() { installed=1; current=0.53.0-beta.7; }; helper_missing() { return 0; }'
        out = self.server_run("--browser", unit_exists=True, hotline_exists=True, before=before)
        actions = self.actions()
        self.assertNotIn("Already up to date", out)
        self.assertTrue(any(a.endswith("hotline-browser /usr/local/bin/hotline-browser") for a in actions), actions)
        self.assertIn(self.BROWSER, actions)

    def test_an_up_to_date_server_without_browser_stays_as_it_is(self):
        before = 'installed_version() { installed=1; current=0.53.0-beta.7; }'
        out = self.server_run("", unit_exists=True, hotline_exists=True, before=before)
        self.assertIn("Already up to date", out)
        self.assertEqual(self.actions(), [])

    def test_a_first_install_at_a_terminal_offers_the_browser_and_no_means_none(self):
        for answer, installs in (("N", False), ("y", True)):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.server_run(self.LISTEN, before=f'has_tty() {{ return 0; }}; ask() {{ echo "PROMPT $1" >>"$LOG"; answer={answer}; }}')
            actions = self.actions()
            self.assertTrue(any(a.startswith("PROMPT Give teammates without a computer a web browser?") for a in actions), actions)
            self.assertEqual(self.BROWSER in actions, installs, actions)
        # Never asked again once installed.
        self.log.unlink()
        self.server_run("", unit_exists=True, hotline_exists=True, before='has_tty() { return 0; }; ask() { echo "PROMPT $1" >>"$LOG"; answer=y; }')
        self.assertFalse([a for a in self.actions() if a.startswith("PROMPT")], self.actions())

    def test_a_first_install_at_a_terminal_says_what_scans_the_qr_and_how_to_leave_before_it_waits(self):
        out = self.server_run(self.LISTEN, sudo_user="agent", before='has_tty() { return 0; }; ask() { answer=n; }; as_desk() { case "$*" in *" pair") return 1 ;; esac; }')
        said = [out.index(line) for line in ("Next, connect a model", "https://testflight.apple.com/join/", "Press Ctrl-C to pair later with: hotline pair\n", "Pair later with: hotline pair\n")]
        self.assertEqual(said, sorted(said), out)

    def test_a_relay_has_no_browser(self):
        out = self.server_run(f"--relay {self.LISTEN} --browser", success=False)
        self.assertIn("leave out --browser", out)
        self.assertEqual(self.actions(), [])

    # -- a Let's Encrypt certificate for a public address ----------------------

    PUBLIC = "--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443"
    TLS_FLAGS = " --tls-cert {tls}/fullchain.pem --tls-key {tls}/privkey.pem"

    def certbot(self, exit_code=0, ip_capable=True, renew_exit=0):
        """A certbot on PATH that records what it is asked and answers --help as 5.12 or 2.9 would."""
        flags = "--ip-address --required-profile" if ip_capable else "--domains"
        self.stub("certbot", f'''case "$1" in
    --help) echo "{flags}" ;;
    renew) echo "CERTBOT $*" >>{shlex.quote(str(self.log))}; exit {renew_exit} ;;
    *) echo "CERTBOT $*" >>{shlex.quote(str(self.log))}; exit {exit_code} ;;
esac''')
        # No firewall here unless a test says so.
        for tool in ("ufw", "firewall-cmd", "iptables", "netfilter-persistent"):
            (self.bin / tool).unlink(missing_ok=True)

    def le_before(self, tty=None):
        """Certbot's folders in the scratch root, the snap's timer present, and the hook kept to read."""
        q = shlex.quote
        before = f'''LETSENCRYPT={q(str(self.root / "letsencrypt"))}
TLS={q(str(self.root / "tls"))}
systemctl() {{ case "$1" in show) systemd_show "$@" ;; *) [ "$1" = cat ] && [ "$2" = snap.certbot.renew.timer ] ;; esac; }}
as_root() {{
    case "$1" in
        sed) "$@" ;;
        {self.SHOW}
        install) case "$*" in
            *" $UNIT") cp "$4" "$UNIT" ;;
            *" $BINARY") echo "$*" >>"$LOG"; cp "$4" "$BINARY" ;;
            *hotline-hook*) echo "$*" >>"$LOG"; cp "$4" {q(str(self.root / "hook"))}; mkdir -p "${{5%/*}}"; cp "$4" "$5" ;;
            *) echo "$*" >>"$LOG" ;;
            esac ;;
        env) case "$*" in *"/certbot "*) "$@" ;; *) echo "$*" >>"$LOG" ;; esac ;;
        */certbot | ufw | firewall-cmd | iptables) "$@" ;;
        *) echo "$*" >>"$LOG" ;;
    esac
}}
'''
        if tty is not None:
            before += f'has_tty() {{ return 0; }}; ask() {{ echo "PROMPT $1" >>"$LOG"; case "$1" in *Encrypt*) answer={tty} ;; *) answer=n ;; esac; }}\n'
        return before

    def certbot_calls(self):
        """What certbot was asked for a certificate; rehearsals() has the renewals it tried."""
        return [a for a in self.actions() if a.startswith("CERTBOT certonly")]

    def rehearsals(self):
        return [a for a in self.actions() if a.startswith("CERTBOT renew")]

    REHEARSAL = "CERTBOT renew --dry-run --quiet --cert-name hotline"

    def test_a_public_ip_gets_a_six_day_certificate_without_an_email_and_the_unit_serves_it(self):
        self.certbot()
        out = self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        self.assertEqual(self.certbot_calls(), [
            "CERTBOT certonly --standalone --non-interactive --agree-tos --register-unsafely-without-email "
            "--keep-until-expiring --cert-name hotline --ip-address 5.6.7.8 --required-profile shortlived"])
        self.assertNotIn("--email", out + "\n".join(self.actions()))
        tls = self.root / "tls"
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file --listen 10.0.0.5:9443 "
            "--public-url https://5.6.7.8:9443" + self.TLS_FLAGS.format(tls=tls)])
        actions = self.actions()
        hook = str(self.root / "letsencrypt/renewal-hooks/deploy/hotline")
        self.assertTrue(any(a.endswith(f"hotline-hook {hook}") for a in actions), actions)
        self.assertIn(f"env RENEWED_LINEAGE={self.root}/letsencrypt/live/hotline {hook}", actions)
        self.assertIn("systemctl enable --now snap.certbot.renew.timer", actions)
        # The certificate is in place before the desk first starts.
        self.assertLess(actions.index(f"env RENEWED_LINEAGE={self.root}/letsencrypt/live/hotline {hook}"),
                        next(i for i, a in enumerate(actions) if "systemctl restart hotline" in a))
        for said in ("installs certbot", "subscriber", "no\nemail address", "port 80", "six-day",
                     "Keep port 80 open"):
            self.assertIn(said, out)

    ORACLE_INPUT = """-P INPUT ACCEPT
-A INPUT -m state --state RELATED,ESTABLISHED -j ACCEPT
-A INPUT -p icmp -j ACCEPT
-A INPUT -i lo -j ACCEPT
-A INPUT -p udp -m udp --sport 123 -j ACCEPT
-A INPUT -p tcp -m state --state NEW -m tcp --dport 22 -j ACCEPT
-A INPUT -j REJECT --reject-with icmp-host-prohibited
"""

    def test_a_renewal_is_rehearsed_once_the_certificate_is_in_place(self):
        self.certbot()
        out = self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        actions = self.actions()
        self.assertEqual(self.rehearsals(), [self.REHEARSAL])
        hook = next(i for i, a in enumerate(actions) if "RENEWED_LINEAGE" in a)
        self.assertLess(hook, actions.index(self.REHEARSAL))
        self.assertLess(actions.index(self.REHEARSAL), next(i for i, a in enumerate(actions) if "systemctl restart hotline" in a))
        self.assertIn("The server now uses a Let's Encrypt certificate for 5.6.7.8, renewed by certbot.", out)
        self.assertNotIn("renewing it would fail", out)

    def rehearsal_fails(self, firewall=()):
        """An install whose certificate came but whose rehearsed renewal did not, with `firewall` stubs on PATH."""
        self.certbot(renew_exit=1)
        for name, body in firewall:
            self.stub(name, body)
        out = self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        self.assertIn("The server now uses a Let's Encrypt certificate for 5.6.7.8, and it works for six days,\n"
                      "but renewing it would fail: Let's Encrypt could not check 5.6.7.8 over port 80,\n"
                      "most likely because the port is closed. Open TCP port 80 to the internet in your\n"
                      "provider's firewall (its security list or group), and on this machine:\n", out)
        self.assertIn("Then run the installer again with --letsencrypt to check.", out)
        self.assertNotIn("renewed by certbot.", out)
        # The certificate works today, so the desk serves it and the install goes on.
        self.assertIn("--tls-cert", self.exec_start()[0])
        self.assertTrue(any("systemctl restart hotline" in a for a in self.actions()))
        return out.split("and on this machine:\n")[1].split("Then run the installer")[0]

    def test_a_failed_rehearsal_names_ufw_when_it_is_active(self):
        hint = self.rehearsal_fails([("ufw", '[ "$1" = status ] && echo "Status: active"'),
                                     ("iptables", f"printf %s {shlex.quote(self.ORACLE_INPUT)}")])
        self.assertEqual(hint, "  sudo ufw allow 80/tcp\n")

    def test_a_failed_rehearsal_names_firewalld_when_it_is_running(self):
        hint = self.rehearsal_fails([("ufw", 'echo "Status: inactive"'), ("firewall-cmd", "echo running")])
        self.assertEqual(hint, "  sudo firewall-cmd --permanent --add-port=80/tcp && sudo firewall-cmd --reload\n")

    def test_a_failed_rehearsal_on_oracles_iptables_names_the_rule_before_its_reject_and_saves_it(self):
        hint = self.rehearsal_fails([("iptables", f"printf %s {shlex.quote(self.ORACLE_INPUT)}"),
                                     ("netfilter-persistent", "exit 0")])
        self.assertEqual(hint, "  sudo iptables -I INPUT 6 -p tcp --dport 80 -m conntrack --ctstate NEW -j ACCEPT"
                               " && sudo netfilter-persistent save\n")

    def test_a_failed_rehearsal_with_iptables_dropping_by_policy_appends_and_says_to_keep_it(self):
        hint = self.rehearsal_fails([("iptables", "printf '%s\\n' '-P INPUT DROP' '-A INPUT -i lo -j ACCEPT'")])
        self.assertEqual(hint, "  sudo iptables -A INPUT -p tcp --dport 80 -m conntrack --ctstate NEW -j ACCEPT\n"
                               "  (and add it to the rules this machine loads at boot)\n")

    def test_a_failed_rehearsal_without_a_firewall_in_use_says_so(self):
        for firewall in ((), [("ufw", 'echo "Status: inactive"'), ("firewall-cmd", "echo not running; exit 252"),
                              ("iptables", "printf '%s\\n' '-P INPUT ACCEPT' '-A INPUT -i lo -j ACCEPT'")]):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            hint = self.rehearsal_fails(firewall)
            self.assertEqual(hint, "  (no firewall found in use here; if this machine has one, allow TCP port 80)\n")

    def test_a_public_hostname_gets_an_ordinary_certificate(self):
        self.certbot(ip_capable=False)
        self.server_run("--listen 10.0.0.5:9443 --public-url https://desk.hotline-test.net:9443 --letsencrypt",
                        before=self.le_before())
        self.assertEqual(self.certbot_calls(), [
            "CERTBOT certonly --standalone --non-interactive --agree-tos --register-unsafely-without-email "
            "--keep-until-expiring --cert-name hotline -d desk.hotline-test.net"])
        self.assertIn("--tls-cert", self.exec_start()[0])

    def test_a_terminal_is_asked_once_and_no_means_the_servers_own_certificate(self):
        self.certbot()
        out = self.server_run(self.PUBLIC, before=self.le_before(tty="n"))
        prompts = [a for a in self.actions() if a.startswith("PROMPT Get a free Let's Encrypt")]
        self.assertEqual(prompts, ["PROMPT Get a free Let's Encrypt certificate for 5.6.7.8? "
                                   "iPhone needs one to reach a server on a public address. y/n"])
        self.assertEqual(self.certbot_calls(), [])
        self.assertNotIn("--tls", self.exec_start()[0])
        self.assertNotIn("Keep port 80 open", out)
        self.log.unlink()
        self.unit.unlink()
        self.server_run(self.PUBLIC, before=self.le_before(tty="y"))
        self.assertEqual(len(self.certbot_calls()), 1)
        self.assertIn("--tls-cert", self.exec_start()[0])

    def test_a_private_address_is_never_asked_about_and_the_flag_says_why_not(self):
        self.certbot()
        for url in ("https://192.168.1.20:9443", "https://100.101.102.103:9443", "https://desk.local:9443",
                    "https://[fd00::5]:9443", "https://127.0.0.1:9443"):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.server_run(f"--listen 10.0.0.5:9443 --public-url {url}", before=self.le_before(tty="y"))
            self.assertFalse([a for a in self.actions() if "Encrypt" in a], self.actions())
            self.assertEqual(self.certbot_calls(), [])
        self.unit.unlink()
        out = self.server_run("--listen 10.0.0.5:9443 --public-url https://192.168.1.20:9443 --letsencrypt",
                              before=self.le_before())
        self.assertIn("Let's Encrypt cannot reach 192.168.1.20", out)
        self.assertEqual(self.certbot_calls(), [])

    def test_a_refused_certificate_says_to_open_port_80_and_the_install_carries_on(self):
        self.certbot(exit_code=1)
        out = self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        self.assertIn("most often port 80 is closed. Open TCP port 80 to the internet", out)
        self.assertIn("run the installer again with --letsencrypt", out)
        self.assertNotIn("--tls", self.exec_start()[0])
        actions = self.actions()
        self.assertTrue(any("systemctl restart hotline" in a for a in actions), actions)
        self.assertFalse([a for a in actions if "RENEWED_LINEAGE" in a], actions)
        self.assertNotIn("Keep port 80 open", out)

    def test_an_old_certbot_is_named_and_never_asked_for_an_ip_certificate(self):
        self.certbot(ip_capable=False)
        out = self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        self.assertIn("cannot get a certificate for an IP address (that needs certbot 5.3 or later)", out)
        self.assertEqual(self.certbot_calls(), [])
        self.assertNotIn("--tls", self.exec_start()[0])

    def test_a_rerun_keeps_the_certificate_and_never_adds_it_twice(self):
        self.certbot()
        self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        served = self.exec_start()
        installed = self.unit.read_text()
        for args in ("", "--no-letsencrypt", "--letsencrypt", "--letsencrypt " + self.PUBLIC):
            self.log.unlink(missing_ok=True)
            self.unit.write_text(installed)
            self.server_run(args, unit_exists=False, hotline_exists=True, before=self.le_before(tty="y"))
            self.assertEqual(self.exec_start(), served, args)
            self.assertEqual(self.exec_start()[0].count("--tls-cert"), 1)
            self.assertFalse([a for a in self.actions() if a.startswith("PROMPT")], args)
            calls = self.certbot_calls()
            if "--letsencrypt" in args.split():
                # certbot itself keeps a certificate that is not due (--keep-until-expiring),
                # and a kept certificate's renewal is rehearsed all the same.
                self.assertEqual(len(calls), 1, args)
                self.assertIn("--keep-until-expiring", calls[0])
                self.assertEqual(self.rehearsals(), [self.REHEARSAL], args)
            else:
                self.assertEqual(calls, [], args)
        # A new address for the server keeps the certificate flags too.
        self.unit.write_text(installed)
        self.log.unlink()
        self.server_run("--listen 10.0.0.6:9443 --public-url https://5.6.7.8:9443", hotline_exists=True,
                        before=self.le_before())
        self.assertTrue(self.exec_start()[0].endswith(self.TLS_FLAGS.format(tls=self.root / "tls")))

    ME = subprocess.run(["id", "-un"], capture_output=True, text=True).stdout.strip()

    def lineage(self):
        """certbot's folder for the hotline certificate, with one in it."""
        lineage = self.root / "letsencrypt/live/hotline"
        lineage.mkdir(parents=True, exist_ok=True)
        (lineage / "fullchain.pem").write_text("CERT\n")
        (lineage / "privkey.pem").write_text("KEY\n")
        return lineage

    def run_hook(self, said, lineage=None, install=None, **env):
        """Runs the deploy hook the installer wrote, as certbot would, where systemctl show answers
        `said` (None: it fails), runuser runs what it is given, and `install` (a shell body) stands
        in for install(1) when given. Returns the run, with every systemctl call in self.calls."""
        hookbin = self.root / "hookbin"
        hookbin.mkdir(exist_ok=True)
        self.calls = self.root / "systemctl-calls"
        self.calls.unlink(missing_ok=True)
        answer = "exit 1" if said is None else f"printf '%s\\n' {shlex.quote(said)}"
        tools = {"systemctl": f'echo "$*" >>{shlex.quote(str(self.calls))}; [ "$1" = show ] || exit 0; {answer}',
                 "runuser": 'while [ "$1" != -- ]; do shift; done; shift; exec "$@"'}
        if install:
            tools["install"] = install
        for name, body in tools.items():
            (hookbin / name).write_text(f"#!/bin/sh\n{body}\n")
            (hookbin / name).chmod(0o755)
        if not install:
            (hookbin / "install").unlink(missing_ok=True)
        return subprocess.run(["sh", str(self.root / "hook")], capture_output=True, text=True,
                              env={**os.environ, "PATH": f"{hookbin}:/usr/bin:/bin",
                                   "RENEWED_LINEAGE": str(lineage or self.lineage()), **env})

    def test_the_deploy_hook_hands_a_renewal_to_the_desk_whole_and_private(self):
        self.certbot()
        self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        ran = self.run_hook(f"User={self.ME}\nNeedDaemonReload=no")
        self.assertEqual(ran.returncode, 0, ran.stderr)
        tls = self.root / "tls"
        self.assertEqual((tls / "fullchain.pem").read_text(), "CERT\n")
        self.assertEqual((tls / "privkey.pem").read_text(), "KEY\n")
        self.assertEqual(tls.stat().st_mode & 0o777, 0o700)
        for name in ("fullchain.pem", "privkey.pem"):
            self.assertEqual((tls / name).stat().st_mode & 0o777, 0o600)
        self.assertEqual(sorted(p.name for p in tls.iterdir()), ["fullchain.pem", "privkey.pem"])
        # Another certificate's renewal is none of its business.
        (self.root / "letsencrypt/live/hotline/fullchain.pem").write_text("OTHER\n")
        self.run_hook(f"User={self.ME}\nNeedDaemonReload=no", lineage=self.root / "elsewhere")
        self.assertEqual((tls / "fullchain.pem").read_text(), "CERT\n")

    def owner_run(self, args, hotline_exists=False, before=""):
        """A first certbot install; the hook as written, and where in the actions each step came."""
        self.certbot()
        out = self.server_run(f"{self.PUBLIC} --letsencrypt {args}", hotline_exists=hotline_exists,
                              before=self.le_before() + before)
        actions = self.actions()
        certonly = next(i for i, a in enumerate(actions) if a.startswith("CERTBOT certonly"))
        hook = next(i for i, a in enumerate(actions) if "hotline-hook" in a)
        return out, (self.root / "hook").read_text(), actions, min(certonly, hook)

    def test_certbots_key_goes_to_the_login_user_chosen_made_ready_before_certbot_runs(self):
        out, hook, actions, first = self.owner_run("--user agent")
        self.assertLess(actions.index(f"install -d -o agent -g agentgroup -m 0700 {self.room}"), first)
        # The unit is in place and read by systemd before certbot runs, and the hook names nobody.
        self.assertLess(actions.index("systemctl daemon-reload"), first)
        self.assertNotIn('"agent"', hook)
        self.assertNotIn('"hotline"', hook)
        self.assertFalse([a for a in actions if a.startswith("useradd")], actions)
        # The key is read as that user before the unit is given it.
        tls = self.root / "tls"
        check = actions.index(f"runuser -u agent -- test -r {tls}/privkey.pem")
        self.assertLess(next(i for i, a in enumerate(actions) if "RENEWED_LINEAGE" in a), check)
        self.assertIn("--tls-cert", self.exec_start()[0])
        self.assertIn("User=agent", self.unit.read_text().splitlines())

    def test_certbots_key_goes_to_a_hotline_account_made_first_on_a_clean_host(self):
        out, hook, actions, first = self.owner_run("--user hotline")
        self.assertLess(next(i for i, a in enumerate(actions) if a.startswith("useradd --system")), first)
        self.assertIn(f"runuser -u hotline -- test -r {self.root}/tls/privkey.pem", actions)
        self.assertIn("--tls-cert", self.exec_start()[0])

    def test_a_hotline_user_already_here_never_gets_the_key_of_a_desk_run_as_someone_else(self):
        out, hook, actions, first = self.owner_run("--user agent", hotline_exists=True)
        self.assertIn(f"runuser -u agent -- test -r {self.root}/tls/privkey.pem", actions)
        self.assertFalse([a for a in actions if a.startswith("useradd") or "-u hotline" in a], actions)

    def test_a_key_the_desks_user_cannot_read_leaves_the_server_its_own_certificate(self):
        before = self.le_before().replace('        */certbot | ufw', '        runuser) echo "$*" >>"$LOG"; return 1 ;;\n        */certbot | ufw')
        self.certbot()
        out = self.server_run(f"{self.PUBLIC} --letsencrypt --user agent", before=before)
        self.assertIn(f"The certificate was copied to {self.root}/tls, but agent cannot read its key there, "
                      "so the server keeps its own certificate.", out)
        self.assertNotIn("--tls", self.exec_start()[0])
        # A user whose name the hook cannot carry plainly gets no certbot at all.
        self.unit.unlink()
        self.log.unlink()
        out = self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before() + "pick_user() { run_user=Agent.Smith; }")
        self.assertIn("Agent.Smith is not a plain user name", out)
        self.assertEqual(self.certbot_calls(), [])
        self.assertNotIn("--tls", self.exec_start()[0])

    def certbot_rerun(self, before, success=True):
        """A re-run asking for certbot's certificate on a server installed on 9443; its output."""
        self.certbot()
        self.server_run(self.PUBLIC, version=self.CLEARS, before=self.le_before())
        self.installed = self.unit.read_text()
        self.log.unlink()
        return self.server_run("--letsencrypt", hotline_exists=True, version=self.CLEARS, before=self.le_before() + before,
                               success=success)

    def test_a_rerun_gives_certbots_key_to_the_user_systemd_runs_the_desk_as_and_no_other(self):
        # systemd's User, from a drop-in say, never the unit file's or a guessed hotline.
        self.certbot_rerun("SYSTEMD_USER=agent\n")
        self.assertIn(f"runuser -u agent -- test -r {self.root}/tls/privkey.pem", self.actions())
        self.assertFalse([a for a in self.actions() if "-u hotline" in a], self.actions())
        self.assertEqual(len(self.certbot_calls()), 1)
        # A User change waiting for daemon-reload, or no User at all.
        for before, reason in (("SYSTEMD_RELOAD=yes\nSYSTEMD_USER=agent\n", "systemd has not read the unit again since it changed"),
                               ("SYSTEMD_USER=\n", "systemd runs the desk as root")):
            self.unit.unlink()
            (self.root / "hook").unlink(missing_ok=True)
            out = self.certbot_rerun(before, success=False)
            self.assertIn(f"systemd cannot run the hotline unit as it is ({reason}), so nothing was changed", out)
            self.assertNotIn("is running", out)
            self.assertEqual(self.actions(), [])
            self.assertFalse((self.root / "hook").exists())
            self.assertEqual(self.unit.read_text(), self.installed)

    def test_a_hook_that_cannot_be_put_in_place_leaves_no_old_one_and_certbot_is_never_run(self):
        hook = self.root / "letsencrypt/renewal-hooks/deploy/hotline"
        for failing in ("*hotline-hook*", "*renewal-hooks/deploy"):
            hook.parent.mkdir(parents=True, exist_ok=True)
            hook.write_text("#!/bin/sh\ninstall -o \"someone-else\" -m 0600 \"$RENEWED_LINEAGE/privkey.pem\" /tmp/key\n")
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.certbot()
            before = self.le_before().replace("        install) case \"$*\" in\n",
                                              f"        install) case \"$*\" in\n            {failing}) return 1 ;;\n")
            before = before.replace("        sed) \"$@\" ;;\n", "        sed) \"$@\" ;;\n        rm) \"$@\" ;;\n")
            out = self.server_run(f"{self.PUBLIC} --letsencrypt --user agent", before=before, success=False)
            self.assertIn("certbot's deploy hook could not be put in place, so certbot was not run and no hotline hook is left", out)
            self.assertEqual(self.certbot_calls(), [])
            self.assertFalse(hook.exists(), failing)
            self.assertFalse(self.unit.exists())

    def test_an_up_to_date_server_is_installed_again_for_a_certificate_or_node(self):
        self.server_install("0.26.0")
        for args, installs in (("--letsencrypt", True), ("--node", True), ("--no-letsencrypt --no-node", False)):
            self.log.unlink(missing_ok=True)
            out = self.run_shell(f"main --server --version 0.26.0 --yes {args}")
            self.assertEqual(self.actions(), ["INSTALL"] if installs else [], args)
            self.assertEqual("Already up to date" in out, not installs, args)

    def test_the_hook_asks_systemd_who_runs_the_desk_and_starts_nothing(self):
        self.certbot()
        self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        hook = (self.root / "hook").read_text()
        self.assertNotIn("--version", hook)
        self.assertNotIn("HOTLINE_INSTALLING", INSTALL.read_text())
        ran = self.run_hook(f"User={self.ME}\nNeedDaemonReload=no")
        self.assertEqual(ran.returncode, 0, ran.stderr)
        self.assertEqual(ran.stderr, "")
        # systemd is only ever asked who runs the desk; nothing is started.
        self.assertEqual(self.calls.read_text(), "show -p User,NeedDaemonReload hotline\n")

    def test_certbot_is_only_for_a_release_that_reads_a_renewed_certificate_itself(self):
        # A desk before 0.53.0-beta.7 reads its certificate only at start, and the hook starts nothing.
        refused = ("a certificate from Let's Encrypt through certbot needs Hotline 0.53.0-beta.7 or later, which serves a "
                   "renewed certificate without a restart, and {version} is not, so nothing was changed")
        self.certbot()
        for version in ("0.53.0-beta.6", "0.52.1", "0.26.0"):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.binary.unlink(missing_ok=True)
            out = self.server_run(f"{self.PUBLIC} --letsencrypt", version=version, before=self.le_before(), success=False)
            self.assertIn(refused.format(version=version), out)
            self.assertEqual(self.actions(), [])
            self.assertFalse(self.unit.exists())
        # A server certbot serves is not moved to such a release, however the run is asked.
        self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        installed = self.unit.read_text()
        self.assertIn("--tls-cert", installed)
        for args in ("", "--letsencrypt", "--no-letsencrypt", "--listen 10.0.0.6:9443 --public-url https://5.6.7.8:9443"):
            self.log.unlink(missing_ok=True)
            out = self.server_run(args, hotline_exists=True, version="0.52.1", before=self.le_before(), success=False)
            self.assertIn(refused.format(version="0.52.1"), out)
            self.assert_refused_unchanged(out, installed)
        # Without certbot such a release installs as before, and from 0.53.0-beta.7 certbot is offered.
        self.unit.unlink()
        self.binary.unlink()
        self.log.unlink(missing_ok=True)
        self.server_run(self.PUBLIC, version="0.52.1", before=self.le_before())
        self.assertNotIn("--tls", self.exec_start()[0])
        for version in ("0.53.0-beta.7", "0.53.0-beta.12", "0.53.0", "0.54.0-beta.1", "1.0.0"):
            self.log.unlink(missing_ok=True)
            self.unit.unlink()
            self.server_run(f"{self.PUBLIC} --letsencrypt", version=version, before=self.le_before())
            self.assertEqual(len(self.certbot_calls()), 1, version)

    OLD_HOOK = '#!/bin/sh\ninstall -o "someone-else" -m 0600 "$RENEWED_LINEAGE/privkey.pem" /tmp/key\n'

    def test_a_rerun_puts_the_current_hook_in_place_of_one_for_another_user_and_it_copies_to_the_user_systemd_names(self):
        self.certbot()
        self.server_run(self.PUBLIC + " --letsencrypt", version=self.CLEARS, before=self.le_before())
        hook = self.root / "letsencrypt/renewal-hooks/deploy/hotline"
        current = hook.read_text()
        # A hook an older installer wrote for the user the desk ran as then; the desk now runs as agent.
        hook.write_text(self.OLD_HOOK)
        self.log.unlink()
        self.server_run("", hotline_exists=True, version=self.CLEARS, before=self.le_before() + "SYSTEMD_USER=agent\n")
        self.assertEqual(self.certbot_calls(), [])
        self.assertEqual(hook.read_text(), current)
        # At each renewal the hook asks systemd, and copies to that user alone.
        copies = self.root / "copies"
        install = (f'echo "$*" >>{shlex.quote(str(copies))}\n'
                   'while [ "${1#-}" != "$1" ]; do case "$1" in -d) dir=1; shift ;; *) shift 2 ;; esac; done\n'
                   'if [ -n "${dir:-}" ]; then mkdir -p "$1"; else cp "$1" "$2"; fi')
        ran = self.run_hook("User=agent\nNeedDaemonReload=no", install=install)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        owners = re.findall(r"-o (\S+)", copies.read_text())
        self.assertEqual(owners, ["agent"] * 3)
        self.assertEqual((self.root / "tls/privkey.pem").read_text(), "KEY\n")
        # Where systemd cannot say for sure, it copies nothing, keeps what is there, fails and says so once.
        (self.root / "tls/privkey.pem").write_text("OLD KEY\n")
        for said in ("User=agent\nNeedDaemonReload=yes", "User=\nNeedDaemonReload=no", "NeedDaemonReload=no",
                     "User=agent", "User=Agent.Smith\nNeedDaemonReload=no", None):
            copies.unlink(missing_ok=True)
            ran = self.run_hook(said, install=install)
            self.assertNotEqual(ran.returncode, 0, said)
            self.assertFalse(copies.exists(), said)
            self.assertEqual((self.root / "tls/privkey.pem").read_text(), "OLD KEY\n")
            self.assertEqual(len(ran.stderr.strip().splitlines()), 1, ran.stderr)
            self.assertIn("so the renewed certificate was not copied", ran.stderr)
        # Once the unit no longer serves certbot's certificate, a re-run takes the hook out.
        self.log.unlink()
        self.unit.write_text(self.unit.read_text().replace(self.TLS_FLAGS.format(tls=self.root / "tls"), ""))
        self.server_run("", hotline_exists=True, version=self.CLEARS, before=self.le_before() + "SYSTEMD_USER=agent\n")
        self.assertFalse(hook.exists())

    def test_a_certbot_setup_that_stops_early_leaves_no_hook_from_before(self):
        hook = self.root / "letsencrypt/renewal-hooks/deploy/hotline"
        for before in ("pick_user() { run_user=Agent.Smith; }\n", "rm -f \"$BIN/certbot\"\n"):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.certbot()
            if "certbot" in before:
                (self.bin / "certbot").unlink()
            hook.parent.mkdir(parents=True, exist_ok=True)
            hook.write_text(self.OLD_HOOK)
            out = self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before() + before.replace("rm -f \"$BIN/certbot\"", ":"))
            self.assertEqual(self.certbot_calls(), [], out)
            self.assertFalse(hook.exists(), before)
            self.assertNotIn("--tls", self.exec_start()[0])

    def test_addresses_are_sorted_into_what_lets_encrypt_can_reach(self):
        cases = {
            "https://5.6.7.8:9443": "5.6.7.8 ip",
            "https://5.6.7.8": "5.6.7.8 ip",
            "https://[2606:4700::1111]:9443/room": "2606:4700::1111 ip",
            "https://desk.hotline-test.net:9443/room": "desk.hotline-test.net name",
            "https://10.1.2.3:9443": "10.1.2.3 private",
            "https://172.20.0.1:9443": "172.20.0.1 private",
            "https://172.32.0.1:9443": "172.32.0.1 ip",
            "https://169.254.1.1:9443": "169.254.1.1 private",
            "https://100.64.0.1:9443": "100.64.0.1 private",
            "https://192.0.2.10:9443": "192.0.2.10 private",
            "https://[::1]:9443": "::1 private",
            "https://[fe80::1]:9443": "fe80::1 private",
            "https://desk:9443": "desk private",
            "https://desk.example:9443": "desk.example private",
            "https://pi.home.arpa": "pi.home.arpa private",
        }
        body = "".join(f'h=$(url_host {shlex.quote(url)}); echo "$h $(address_kind "$h")"\n' for url in cases)
        self.assertEqual(self.run_shell(body).splitlines(), list(cases.values()))

    def find_certbot(self, kind, candidate, managers=("apt-get",), snap=False):
        """The real find_certbot on a machine with no certbot, with what its packages would offer."""
        for manager in self.MANAGERS:
            (self.bin / manager).unlink(missing_ok=True)
        for manager in managers:
            self.stub(manager, "exit 0")
        self.stub("apt-cache", f'echo "  Installed: (none)"; echo "  Candidate: {candidate}"')
        if snap:
            self.stub("snap", "exit 0")
        return self.run_shell(f'''
as_root() {{ echo "$*" >>"$LOG"; }}
find_certbot {kind} && echo "FOUND $certbot" || echo NONE
''', path=f"{self.bin}:{self.system_without_managers()}")

    def test_certbot_comes_from_snap_else_a_package_new_enough_for_the_address(self):
        # A name, since this test's snap puts no certbot in /snap/bin for --help to answer.
        out = self.find_certbot("name", "2.9.0-1", snap=True)
        self.assertIn("FOUND /snap/bin/certbot", out)
        self.assertEqual(self.actions(), ["snap install --classic certbot"])
        self.log.unlink()
        out = self.find_certbot("ip", "2.9.0-1")
        self.assertIn("certbot package is 2.9.0, and a certificate for an IP address needs 5.3 or later", out)
        self.assertIn("NONE", out)
        self.assertEqual(self.actions(), ["apt-get update -q"])
        self.log.unlink()
        self.find_certbot("name", "2.9.0-1")
        self.assertIn("env DEBIAN_FRONTEND=noninteractive apt-get install -y certbot", self.actions())
        self.log.unlink()
        self.find_certbot("ip", "1:5.12.0-1")
        self.assertIn("env DEBIAN_FRONTEND=noninteractive apt-get install -y certbot", self.actions())

    def test_without_a_packaged_or_snap_timer_one_renews_twice_a_day(self):
        out = self.run_shell(f'''
systemctl() {{ [ "$1" = cat ] && [ "$2" = certbot-renew.timer ]; }}
as_root() {{ echo "$*" >>"$LOG"; }}
renewal_timer
systemctl() {{ return 1; }}
work={shlex.quote(str(self.root))}
certbot=/usr/bin/certbot
renewal_timer
cat "$work/hotline-certbot.timer" "$work/hotline-certbot.service"
''')
        actions = self.actions()
        self.assertEqual(actions[0], "systemctl enable --now certbot-renew.timer")
        self.assertIn("systemctl enable --now hotline-certbot.timer", actions)
        self.assertIn("OnCalendar=*-*-* 00,12:00:00", out)
        self.assertIn("ExecStart=/usr/bin/certbot -q renew", out)

    # -- a private address for phones and other desks ---------------------------

    PRIVATE = "--listen 10.0.0.250:9443 --public-url https://10.0.0.250:9443"
    WARNING = ("Phones and other desks will reach this server at https://10.0.0.250:9443.\n"
               "That address only works on this network, or over a VPN into it.\n"
               "If that is how you will connect, keep it.\n")

    def address_run(self, args, answers=(), tty=True, **kwargs):
        """server() where each address question gets the next of `answers` ("" is Enter) and every other question no."""
        queue = self.root / "answers"
        queue.write_text("".join(f"{a}\n" for a in answers))
        q = shlex.quote(str(queue))
        before = f'''ask() {{
    echo "PROMPT $1 [$2]" >>"$LOG"
    case "$1" in
        Address*) answer=$(sed -n 1p {q}); sed -i.x 1d {q}; [ -n "$answer" ] || answer=$2 ;;
        *) answer=n ;;
    esac
}}
'''
        if tty:
            before += "has_tty() { return 0; }\n"
        return self.server_run(args, before=before, **kwargs)

    def address_prompts(self):
        return [a for a in self.actions() if a.startswith("PROMPT Address")]

    def public_url(self):
        return self.exec_start()[0].split("--public-url ")[1].split(" ")[0]

    def test_a_private_address_is_explained_and_enter_keeps_it(self):
        out = self.address_run(self.PRIVATE, [""])
        self.assertIn(self.WARNING + "\nTo connect from anywhere, the server needs an address the internet\n"
                      "can reach: a public IP that does not change, or a hostname.\n", out)
        self.assertEqual(self.address_prompts(), ["PROMPT Address for phones and other desks [10.0.0.250]"])
        self.assertEqual(self.public_url(), "https://10.0.0.250:9443")
        self.assertFalse([a for a in self.actions() if "Encrypt" in a], self.actions())

    def test_a_public_ip_typed_for_a_private_one_keeps_the_port_and_is_offered_a_certificate(self):
        self.address_run(self.PRIVATE, ["5.6.7.8"])
        self.assertEqual(self.public_url(), "https://5.6.7.8:9443")
        self.assertIn("--listen 10.0.0.250:9443 ", self.exec_start()[0])
        prompts = [a for a in self.actions() if a.startswith("PROMPT")]
        address = prompts.index("PROMPT Address for phones and other desks [10.0.0.250]")
        certificate = next(i for i, a in enumerate(prompts) if a.startswith("PROMPT Get a free Let's Encrypt certificate for 5.6.7.8?"))
        self.assertLess(address, certificate)

    def test_a_hostname_or_ipv6_address_takes_the_private_ones_place_with_its_path(self):
        for typed, url in (("desk.hotline-test.net", "https://desk.hotline-test.net:9443/room"),
                           ("https://desk.hotline-test.net:1234/x", "https://desk.hotline-test.net:9443/room"),
                           ("2606:4700::1111", "https://[2606:4700::1111]:9443/room")):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.address_run("--listen 10.0.0.250:9443 --public-url https://10.0.0.250:9443/room", [typed])
            self.assertEqual(self.public_url(), url, typed)

    def test_something_that_is_not_a_public_address_is_asked_for_once_more_then_the_private_one_is_kept(self):
        out = self.address_run(self.PRIVATE, ["not a host!", "192.168.1.9"])
        self.assertEqual(len(self.address_prompts()), 2)
        self.assertIn("not a host! is not a public IP address or hostname; try again, or press Enter to keep 10.0.0.250.", out)
        self.assertIn("192.168.1.9 is not a public IP address or hostname; keeping 10.0.0.250.", out)
        self.assertEqual(self.public_url(), "https://10.0.0.250:9443")
        self.log.unlink()
        self.unit.unlink()
        self.address_run(self.PRIVATE, ["desk|x", "5.6.7.8"])
        self.assertEqual(self.public_url(), "https://5.6.7.8:9443")

    def test_without_a_terminal_a_private_address_is_explained_and_left_as_it_is(self):
        out = self.address_run(self.PRIVATE, tty=False)
        self.assertIn(self.WARNING + "To connect from anywhere, pass --public-url with a public IP that does not change, or a hostname.\n", out)
        self.assertEqual(self.address_prompts(), [])
        self.assertEqual(self.public_url(), "https://10.0.0.250:9443")

    def test_a_public_address_is_never_questioned_even_when_the_server_listens_on_a_private_one(self):
        for url in ("https://5.6.7.8:9443", "https://desk.hotline-test.net:9443"):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            out = self.address_run(f"--listen 10.0.0.5:9443 --public-url {url}", ["9.9.9.9"])
            self.assertEqual(self.address_prompts(), [])
            self.assertNotIn("only works on this network", out)
            self.assertEqual(self.public_url(), url)

    def test_loopback_and_a_rerun_that_sets_no_address_are_not_questioned(self):
        out = self.address_run("--listen 127.0.0.1:9443 --public-url https://127.0.0.1:9443", ["5.6.7.8"])
        self.assertEqual(self.address_prompts(), [])
        self.assertNotIn("only works on this network", out)
        self.unit.write_text(self.unit.read_text().replace("127.0.0.1", "10.0.0.250"))
        self.log.unlink()
        out = self.address_run("", ["5.6.7.8"], hotline_exists=True)
        self.assertEqual(self.address_prompts(), [])
        self.assertEqual(self.public_url(), "https://10.0.0.250:9443")

    # -- Let's Encrypt from the server itself, on port 443 ----------------------

    BUILTIN = "--listen 10.0.0.5:443 --public-url https://5.6.7.8"
    CAPABILITY = "AmbientCapabilities=CAP_NET_BIND_SERVICE"

    def fresh_run(self, guess, answers=(), in_use=False, consent="y", **kwargs):
        """A first install at a terminal, without --yes, on a machine whose own address is `guess`
        and on a release that gets its own certificate: Listen on and Phones and other desks take
        their suggestion, each Address question the next of `answers` ("" is Enter), Let's
        Encrypt's question `consent`, every other question no. `in_use` has something on 443."""
        self.certbot()
        if in_use:
            self.stub("ss", 'echo "LISTEN 0 4096 0.0.0.0:443 0.0.0.0:*"')
        else:
            self.stub("ss", "exit 0")
        queue = self.root / "answers"
        queue.write_text("".join(f"{a}\n" for a in answers))
        q = shlex.quote(str(queue))
        before = self.le_before() + f'''host_address() {{ echo {guess}; }}
has_tty() {{ return 0; }}
ask() {{
    echo "PROMPT $1 [$2]" >>"$LOG"
    case "$1" in
        Listen*|Phones*) answer=$2 ;;
        Address*) answer=$(sed -n 1p {q}); sed -i.x 1d {q}; [ -n "$answer" ] || answer=$2 ;;
        "Get the certificate from Let's Encrypt?"*) answer={consent} ;;
        *) answer=n ;;
    esac
}}
'''
        kwargs.setdefault("version", self.CLEARS)
        return self.server_run("", before=before + kwargs.pop("before", ""), yes=False, **kwargs)

    def prompts(self):
        return [a for a in self.actions() if a.startswith("PROMPT")]

    def where_prompts(self):
        return [a for a in self.prompts() if a.startswith(("PROMPT Listen", "PROMPT Phones"))]

    def consent_prompts(self):
        return [a for a in self.prompts() if "Encrypt" in a]

    CONSENT = ("The server can get a free certificate for {host} from Let's Encrypt and renew\n"
               "it itself. That accepts Let's Encrypt's Subscriber Agreement\n"
               "(https://letsencrypt.org/repository/). No email address is given. The certificate,\n"
               "and so {host}, will appear in public certificate logs that anyone can search.\n")

    def assert_builtin(self, out, listen, url, host="5.6.7.8"):
        self.assertEqual(self.exec_start(), [
            f"ExecStart=/usr/local/bin/hotline serve --store file --listen {listen} --public-url {url} --tls letsencrypt"])
        self.assertEqual(self.certbot_calls(), [])
        self.assertEqual(self.rehearsals(), [])
        unit = self.unit.read_text().splitlines()
        self.assertEqual(unit[unit.index("UMask=0077") + 1], self.CAPABILITY)
        self.assertIn(self.CONSENT.format(host=host), out)
        for said in ("--no-letsencrypt", "The one thing left to do: open TCP port 443 to the internet"):
            self.assertIn(said, out)
        self.assertNotIn("port 80", out)
        self.assertNotIn("Open the port for your phones", out)

    def assert_own_certificate(self, out):
        self.assertNotIn("--tls", self.exec_start()[0])
        self.assertEqual(self.certbot_calls(), [])
        self.assertNotIn("The one thing left to do", out)

    def test_a_first_install_suggests_443_and_asks_before_a_public_address_gets_its_own_certificate(self):
        out = self.fresh_run("5.6.7.8")
        self.assertEqual(self.where_prompts(), ["PROMPT Listen on [5.6.7.8:443]",
                                              "PROMPT Phones and other desks connect to [https://5.6.7.8]"])
        # Asked once, after it is said what yes means, and yes is the default.
        self.assertEqual(self.consent_prompts(), ["PROMPT Get the certificate from Let's Encrypt? y/n [y]"])
        self.assertLess(out.index("public certificate logs"), out.index("The one thing left"))
        self.assert_builtin(out, "5.6.7.8:443", "https://5.6.7.8")

    def test_no_at_the_question_keeps_the_servers_own_certificate(self):
        out = self.fresh_run("5.6.7.8", consent="n")
        self.assertEqual(len(self.consent_prompts()), 1)
        self.assertIn(self.CONSENT.format(host="5.6.7.8"), out)
        self.assertIn("The server keeps its own certificate, which iPhone accepts only on the same network.", out)
        self.assert_own_certificate(out)
        # Port 443 is still the desk's, with the capability this release clears.
        self.assertIn(self.CAPABILITY, self.unit.read_text().splitlines())

    def test_an_unattended_first_install_never_accepts_for_anyone_without_the_flag(self):
        self.certbot()
        for yes, before in ((True, 'has_tty() { return 0; }; ask() { echo "PROMPT $1" >>"$LOG"; answer=y; }'),
                            (False, "")):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            out = self.server_run(self.BUILTIN, version=self.CLEARS, yes=yes, before=self.le_before() + before)
            self.assertEqual(self.consent_prompts(), [], yes)
            self.assertNotIn("Subscriber Agreement", out)
            self.assertNotIn("certificate logs", out)
            self.assertIn("The server keeps its own certificate. For a free one from Let's Encrypt, which iPhone "
                          "needs off this network, run the installer again with --letsencrypt.\n", out)
            self.assert_own_certificate(out)

    def test_a_cloud_machine_types_its_public_address_for_its_private_one_and_keeps_443(self):
        out = self.fresh_run("10.0.0.250", ["5.6.7.8"])
        self.assertEqual(self.address_prompts(), ["PROMPT Address for phones and other desks [10.0.0.250]"])
        self.assert_builtin(out, "10.0.0.250:443", "https://5.6.7.8")

    def test_a_home_server_on_443_keeps_its_own_certificate(self):
        out = self.fresh_run("192.168.1.20", [""])
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file --listen 192.168.1.20:443 --public-url https://192.168.1.20"])
        self.assertIn(self.CAPABILITY, self.unit.read_text().splitlines())
        self.assertEqual(self.consent_prompts(), [])
        self.assertNotIn("Subscriber", out)
        self.assertIn("Open the port for your phones and other desks and nothing else.", out)

    def test_443_in_use_is_said_and_9443_suggested_with_certbot_offered_as_before(self):
        out = self.fresh_run("5.6.7.8", in_use=True, consent="n")
        self.assertIn("Port 443 is in use on this machine, so the server takes 9443.", out)
        self.assertEqual(self.where_prompts(), ["PROMPT Listen on [5.6.7.8:9443]",
                                              "PROMPT Phones and other desks connect to [https://5.6.7.8:9443]"])
        self.assertTrue([a for a in self.prompts() if a.startswith("PROMPT Get a free Let's Encrypt")], self.prompts())
        self.assertNotIn("--tls letsencrypt", self.exec_start()[0])
        self.assertNotIn(self.CAPABILITY, self.unit.read_text())

    def test_without_ss_443_is_still_suggested_and_said_to_be_unchecked(self):
        # `command` cannot be stubbed portably, so ss is kept off PATH instead.
        self.certbot()
        (self.bin / "ss").unlink(missing_ok=True)
        if shutil.which("ss", path="/usr/bin:/bin"):
            self.skipTest("this machine has ss in /usr/bin or /bin")
        self.log.unlink(missing_ok=True)
        self.unit.unlink(missing_ok=True)
        queue_before = self.le_before() + '''host_address() { echo 5.6.7.8; }
has_tty() { return 0; }
ask() { echo "PROMPT $1 [$2]" >>"$LOG"; case "$1" in Listen*|Phones*) answer=$2 ;; *Encrypt*) answer=y ;; *) answer=n ;; esac; }
'''
        out = self.server_run("", before=queue_before, version=self.CLEARS, yes=False)
        self.assertIn("This machine has no ss to see whether port 443 is free", out)
        self.assertIn("PROMPT Listen on [5.6.7.8:443]", self.prompts())

    def test_flags_on_443_choose_the_server_itself_only_with_letsencrypt(self):
        self.certbot()
        for url, host in (("https://5.6.7.8", "5.6.7.8"), ("https://5.6.7.8:443", "5.6.7.8"),
                          ("https://desk.hotline-test.net/room", "desk.hotline-test.net")):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            out = self.server_run(f"--listen 10.0.0.5:443 --public-url {url} --letsencrypt", before=self.le_before(),
                                  version=self.CLEARS)
            self.assert_builtin(out, "10.0.0.5:443", url.replace(":443", ""), host=host)
            self.assertEqual(self.consent_prompts(), [])
        self.log.unlink()
        self.unit.unlink()
        out = self.server_run(f"{self.BUILTIN} --no-letsencrypt", before=self.le_before(), version=self.CLEARS)
        self.assertNotIn("--tls", self.exec_start()[0])
        self.assertIn(self.CAPABILITY, self.unit.read_text())
        self.assertNotIn("Subscriber", out)

    def test_the_one_thing_left_names_this_machines_firewall_command_for_443(self):
        for firewall, hint in (
                ([("ufw", '[ "$1" = status ] && echo "Status: active"')], "  sudo ufw allow 443/tcp\n"),
                ([("firewall-cmd", "echo running")],
                 "  sudo firewall-cmd --permanent --add-port=443/tcp && sudo firewall-cmd --reload\n"),
                ([("iptables", f"printf %s {shlex.quote(self.ORACLE_INPUT)}"), ("netfilter-persistent", "exit 0")],
                 "  sudo iptables -I INPUT 6 -p tcp --dport 443 -m conntrack --ctstate NEW -j ACCEPT"
                 " && sudo netfilter-persistent save\n"),
                ((), "  (no firewall found in use here; if this machine has one, allow TCP port 443)\n")):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.certbot()
            for name, body in firewall:
                self.stub(name, body)
            out = self.server_run(f"{self.BUILTIN} --letsencrypt", before=self.le_before(), version=self.CLEARS)
            said = out.split("again at each renewal:\n")[1].split("Until then")[0]
            self.assertEqual(said, hint)

    def test_behind_a_mapping_the_firewall_command_names_the_local_port_and_the_provider_443(self):
        self.certbot()
        self.stub("ufw", '[ "$1" = status ] && echo "Status: active"')
        out = self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8 --letsencrypt",
                              before=self.le_before(), version=self.CLEARS)
        self.assertTrue(self.exec_start()[0].endswith("--listen 10.0.0.5:9443 --public-url https://5.6.7.8 --tls letsencrypt"))
        self.assertIn("passed on to port 9443 here", out)
        said = out.split("On this machine, allow port 9443:\n")[1].split("Until then")[0]
        self.assertEqual(said, "  sudo ufw allow 9443/tcp\n")
        self.assertNotIn("allow 443/tcp", out)
        self.assertNotIn(self.CAPABILITY, self.unit.read_text())

    def test_behind_a_mapping_firewalld_is_told_the_local_port_never_a_service_for_another(self):
        self.certbot()
        self.stub("firewall-cmd", "echo running")
        out = self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8 --letsencrypt",
                              before=self.le_before(), version=self.CLEARS)
        said = out.split("On this machine, allow port 9443:\n")[1].split("Until then")[0]
        self.assertEqual(said, "  sudo firewall-cmd --permanent --add-port=9443/tcp && sudo firewall-cmd --reload\n")
        self.assertNotIn("--add-service", out)

    def test_a_consent_nobody_could_answer_is_declined_and_only_enter_takes_its_default(self):
        source = INSTALL.read_text()
        ask = source[source.index("ask() {"):source.index("has_tty() {")]
        typed = self.root / "typed"
        ask = ask.replace(">/dev/tty", f">>{shlex.quote(str(self.root / 'screen'))}").replace("</dev/tty", f"<{shlex.quote(str(typed))}")
        self.assertEqual(ask.count(str(typed)), 1)
        before = self.le_before() + "has_tty() { return 0; }\n" + ask
        # The input ends before an answer: no to Let's Encrypt, and no to Node.js.
        typed.write_text("")
        out = self.server_run(self.BUILTIN, before=before, version=self.CLEARS, yes=False)
        self.assertIn(self.CONSENT.format(host="5.6.7.8"), out)
        self.assertIn("The server keeps its own certificate, which iPhone accepts only on the same network.", out)
        self.assert_own_certificate(out)
        self.assertIn("To add it later, install Node.js", out)
        self.assertIn("Get the certificate from Let's Encrypt? y/n [y]: ", (self.root / "screen").read_text())
        # Half an answer that never ended its line is no answer either.
        self.unit.unlink()
        self.binary.unlink()
        self.log.unlink()
        typed.write_text("y")
        out = self.server_run(self.BUILTIN, before=before, version=self.CLEARS, yes=False)
        self.assert_own_certificate(out)
        # Enter on purpose takes the default, yes.
        self.unit.unlink()
        self.binary.unlink()
        self.log.unlink()
        typed.write_text("\n")
        out = self.server_run(self.BUILTIN, before=before, version=self.CLEARS, yes=False)
        self.assert_builtin(out, "10.0.0.5:443", "https://5.6.7.8")

    def test_an_installed_server_moves_to_the_server_itself_only_when_asked_and_keeps_it(self):
        self.certbot()
        self.server_run(f"{self.BUILTIN} --no-letsencrypt", before=self.le_before(), version=self.CLEARS)
        own = self.unit.read_text()
        # A re-run with nothing asked changes nothing.
        self.log.unlink()
        self.server_run("", hotline_exists=True, before=self.le_before(tty="y"), version=self.CLEARS)
        self.assertEqual(self.unit.read_text(), own)
        self.assertFalse(self.prompts(), self.actions())
        # --letsencrypt on 443 is the server itself, never certbot, and later re-runs keep it.
        self.server_run("--letsencrypt", hotline_exists=True, before=self.le_before(), version=self.CLEARS)
        self.assertTrue(self.exec_start()[0].endswith(" --tls letsencrypt"), self.exec_start())
        self.assertEqual(self.certbot_calls(), [])
        served = self.exec_start()
        for args in ("", self.BUILTIN):
            self.server_run(args, hotline_exists=True, before=self.le_before(), version=self.CLEARS)
            self.assertEqual(self.exec_start(), served, args)
            self.assertEqual(self.unit.read_text().count(self.CAPABILITY), 1, args)
        # Moved to another port it could never be checked on: its own certificate, and no capability.
        out = self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443", hotline_exists=True,
                              before=self.le_before(), version=self.CLEARS)
        self.assertIn("Let's Encrypt only checks port 443, so on port 9443 the server uses its own certificate", out)
        self.assertNotIn("--tls", self.exec_start()[0])
        self.assertNotIn(self.CAPABILITY, self.unit.read_text())

    def builtin_installed(self):
        """A server installed with --tls letsencrypt on 443, by a release that may."""
        self.certbot()
        self.server_run(f"{self.BUILTIN} --letsencrypt", before=self.le_before(), version=self.CLEARS)
        self.assertTrue(self.exec_start()[0].endswith(" --tls letsencrypt"))
        self.log.unlink()

    def test_no_letsencrypt_on_a_rerun_turns_the_servers_own_lets_encrypt_off(self):
        self.builtin_installed()
        out = self.server_run("--no-letsencrypt", hotline_exists=True, before=self.le_before(), version=self.CLEARS)
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file --listen 10.0.0.5:443 --public-url https://5.6.7.8"])
        self.assertIn("The server stops getting its own certificate from Let's Encrypt", out)
        self.assertIn(self.CAPABILITY, self.unit.read_text().splitlines())
        # Later re-runs keep it off.
        self.server_run("", hotline_exists=True, before=self.le_before(), version=self.CLEARS)
        self.assertNotIn("--tls", self.exec_start()[0])

    def test_no_letsencrypt_on_an_up_to_date_server_is_not_already_up_to_date(self):
        self.server_install(self.CLEARS)
        self.unit.write_text("ExecStart=/usr/local/bin/hotline serve --store file --listen 10.0.0.5:443 "
                             "--public-url https://5.6.7.8 --tls letsencrypt\n")
        out = self.run_shell(f"main --server --version {self.CLEARS} --yes --no-letsencrypt")
        self.assertEqual(self.actions(), ["INSTALL"])
        self.assertNotIn("Already up to date", out)
        # A server without it has nothing to turn off.
        self.log.unlink()
        self.unit.write_text("ExecStart=/usr/local/bin/hotline serve --store file --listen 10.0.0.5:9443 "
                             "--public-url https://5.6.7.8:9443\n")
        out = self.run_shell(f"main --server --version {self.CLEARS} --yes --no-letsencrypt")
        self.assertEqual(self.actions(), [])
        self.assertIn("Already up to date", out)

    def test_no_letsencrypt_leaves_certbots_certificate_and_says_so(self):
        self.certbot()
        self.server_run(f"{self.PUBLIC} --letsencrypt", before=self.le_before())
        served = self.exec_start()
        self.log.unlink()
        out = self.server_run("--no-letsencrypt", hotline_exists=True, before=self.le_before())
        self.assertEqual(self.exec_start(), served)
        self.assertIn("This server's certificate comes from certbot, and --no-letsencrypt leaves it as it is", out)
        self.assertEqual(self.certbot_calls(), [])

    def test_a_unit_written_with_equals_signs_is_read_as_the_desk_reads_it(self):
        # --no-letsencrypt really turns --tls=letsencrypt off, and an up-to-date
        # server is installed again for it.
        self.builtin_installed()
        self.unit.write_text(self.unit.read_text().replace(" --tls letsencrypt", " --tls=letsencrypt"))
        out = self.server_run("--no-letsencrypt", hotline_exists=True, before=self.le_before(), version=self.CLEARS)
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file --listen 10.0.0.5:443 --public-url https://5.6.7.8"])
        self.assertIn("The server stops getting its own certificate from Let's Encrypt", out)
        self.server_install(self.CLEARS)
        self.unit.write_text("ExecStart=/usr/local/bin/hotline serve --store file --listen=10.0.0.5:443 "
                             "--public-url=https://5.6.7.8 --tls=letsencrypt\n")
        self.log.unlink(missing_ok=True)
        out = self.run_shell(f"main --server --version {self.CLEARS} --yes --no-letsencrypt")
        self.assertEqual(self.actions(), ["INSTALL"])
        # certbot's --tls-cert=PATH --tls-key=PATH is kept once, in the form the installer writes,
        # and --no-letsencrypt says it leaves it.
        self.certbot()
        tls = self.root / "tls"
        self.unit.write_text((self.PACKAGING / "hotline.service").read_text().replace(
            "--listen 192.0.2.10:9443 --public-url https://desk.example:9443",
            f"--listen=10.0.0.5:9443 --tls-key={tls}/privkey.pem --public-url=https://5.6.7.8:9443 --tls-cert={tls}/fullchain.pem"))
        self.log.unlink(missing_ok=True)
        out = self.server_run("--no-letsencrypt", hotline_exists=True, before=self.le_before())
        self.assertIn("This server's certificate comes from certbot, and --no-letsencrypt leaves it as it is", out)
        self.log.unlink(missing_ok=True)
        self.server_run("--listen 10.0.0.6:9443 --public-url https://5.6.7.8:9443", hotline_exists=True, before=self.le_before())
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file --listen 10.0.0.6:9443 --public-url https://5.6.7.8:9443"
            + self.TLS_FLAGS.format(tls=tls)])
        # A relay written --capabilities=relay stays a relay.
        self.unit.write_text("ExecStart=/usr/local/bin/hotline serve --store file --capabilities=relay --listen 10.0.0.5:9443\n")
        out = self.server_run("", hotline_exists=True, success=False)
        self.assertIn("this server runs only a relay", out)

    def test_a_new_private_address_drops_the_servers_own_lets_encrypt(self):
        self.builtin_installed()
        out = self.server_run("--listen 10.0.0.5:443 --public-url https://192.168.1.20", hotline_exists=True,
                              before=self.le_before(), version=self.CLEARS)
        self.assertIn("Let's Encrypt cannot reach 192.168.1.20 from the internet, so the server uses its own certificate there", out)
        self.assertNotIn("--tls", self.exec_start()[0])

    # -- privilege: only a release that clears it gets port 443 -----------------

    def test_a_release_that_cannot_clear_the_capability_never_gets_a_low_port(self):
        self.certbot()
        for version in ("0.26.0", "0.53.0-beta.7", "0.52.1"):
            for args in (self.BUILTIN, f"{self.BUILTIN} --no-letsencrypt", "--listen 10.0.0.5:80 --public-url https://5.6.7.8:80"):
                self.log.unlink(missing_ok=True)
                self.unit.unlink(missing_ok=True)
                out = self.server_run(args, before=self.le_before(), version=version, success=False)
                self.assertIn(f"Hotline {version} would pass its permission to use port", out)
                self.assertIn("so it is not given that port", out)
                self.assertFalse([a for a in self.actions() if str(self.binary) in a.split()], self.actions())
                self.assertFalse(self.unit.exists())
        # Above 1023 the old release installs as before, with no capability.
        self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443", before=self.le_before(), version="0.53.0-beta.7")
        self.assertNotIn(self.CAPABILITY, self.unit.read_text())

    def test_releases_from_the_one_that_clears_it_on_get_the_capability(self):
        for version in (self.CLEARS, "0.53.0-beta.12", "0.53.0", "0.54.0-beta.1", "1.0.0"):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.server_run(f"{self.BUILTIN} --no-letsencrypt", version=version)
            self.assertEqual(self.unit.read_text().count(self.CAPABILITY), 1, version)

    def test_a_release_is_judged_by_the_mark_in_its_binary_never_by_its_number(self):
        # The installer looks for the very bytes the binary carries.
        self.assertIn(self.MARK.decode(), INSTALL.read_text())
        # A binary with the mark gets port 443 whatever its number says, and one
        # without it never does, however new its number.
        self.server_run(f"{self.BUILTIN} --no-letsencrypt", version="0.26.0", mark=True)
        self.assertEqual(self.unit.read_text().count(self.CAPABILITY), 1)
        self.unit.unlink()
        self.log.unlink()
        out = self.server_run(f"{self.BUILTIN} --no-letsencrypt", version="1.0.0", mark=False, success=False)
        self.assertIn("Hotline 1.0.0 would pass its permission to use port 443", out)
        self.assertFalse(self.unit.exists())
        self.assertFalse([a for a in self.actions() if str(self.binary) in a.split()], self.actions())

    def assert_refused_unchanged(self, out, installed):
        """A refusal before the first change: the unit as it was, nothing installed or restarted."""
        self.assertEqual(self.unit.read_text(), installed)
        self.assertEqual(self.actions(), [])
        self.assertNotIn("is running", out)

    def refused(self, version, reason):
        """What a release without the mark is told under a unit systemd has loaded that is no place for it."""
        return (f"Hotline {version} would pass any permission to use a port below 1024 on to every program teammates "
                f"run and cannot get its own certificate, so it is not put under this unit as systemd has it ({reason}); "
                "first, on the release it runs now, run the installer again with --listen IP:9443 --no-letsencrypt "
                f"and no --version and take any AmbientCapabilities line out of the unit's drop-ins, and only then "
                f"install {version}")

    GRANT = "systemd gives the desk AmbientCapabilities=cap_net_bind_service"

    def test_a_downgrade_over_a_unit_with_the_capability_or_its_own_certificate_is_refused(self):
        self.builtin_installed()
        installed = self.unit.read_text()
        # Its own certificate, which the older release cannot get, in either form and
        # whatever else the run asks for, on 443 and so with the capability.
        for unit in (installed, installed.replace(" --tls letsencrypt", " --tls=letsencrypt")):
            self.unit.write_text(unit)
            for args in ("", "--no-letsencrypt", "--no-letsencrypt --listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443"):
                self.log.unlink(missing_ok=True)
                out = self.server_run(args, hotline_exists=True, before=self.le_before(), version="0.53.0-beta.7", success=False)
                self.assertIn(self.refused("0.53.0-beta.7", "systemd gives the desk AmbientCapabilities=CAP_NET_BIND_SERVICE"), out)
                self.assert_refused_unchanged(out, unit)
        # Without either, a unit on 443 refuses a downgrade, and a downgrade that also
        # moves to 9443 is two steps, never one.
        self.unit.write_text(installed.replace(" --tls letsencrypt", "").replace(self.CAPABILITY + "\n", ""))
        installed = self.unit.read_text()
        for args in ("", "--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443"):
            self.log.unlink(missing_ok=True)
            out = self.server_run(args, hotline_exists=True, before=self.le_before(), version="0.52.1", success=False)
            self.assertIn(self.refused("0.52.1", "the desk listens on port 443"), out)
            self.assert_refused_unchanged(out, installed)
        # Moved first on the release it runs, the downgrade goes ahead with no capability.
        self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443", hotline_exists=True,
                        before=self.le_before(), version=self.CLEARS)
        self.assertNotIn(self.CAPABILITY, self.unit.read_text())
        self.log.unlink()
        self.server_run("", hotline_exists=True, before=self.le_before(), version="0.52.1")
        self.assertNotIn("AmbientCapabilities", self.unit.read_text())
        self.assertTrue([a for a in self.actions() if a.endswith(f" {self.binary}")], self.actions())

    def high_port_installed(self):
        """A server on 9443 installed by a release with the mark, its unit with no capability."""
        self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443", version=self.CLEARS)
        self.assertNotIn("AmbientCapabilities", self.unit.read_text())
        self.log.unlink()
        return self.unit.read_text()

    def test_an_old_release_is_judged_by_the_unit_systemd_has_loaded_however_it_got_there(self):
        installed = self.high_port_installed()
        tls = "/usr/local/bin/hotline serve --store file --listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443"
        for before, reason in (
                # A drop-in in a folder the person installing cannot read: only systemd knows it.
                ("SYSTEMD_DROPINS=/root/private/hotline.service.d/port.conf SYSTEMD_AMBIENT=cap_net_bind_service", self.GRANT),
                # An override of ExecStart on a high port that gets its own certificate.
                (f"SYSTEMD_DROPINS=/etc/systemd/system/hotline.service.d/tls.conf SYSTEMD_EXEC='{tls} --tls=letsencrypt'",
                 "the desk gets its own certificate from Let's Encrypt, with --tls letsencrypt"),
                (f"SYSTEMD_EXEC='{tls.replace(':9443 --public', ':80 --public')}'", "the desk listens on port 80")):
            self.log.unlink(missing_ok=True)
            out = self.server_run("", hotline_exists=True, version="0.52.1", success=False, before=before)
            self.assertIn(self.refused("0.52.1", reason), out)
            self.assert_refused_unchanged(out, installed)
            self.assertFalse(list(self.root.glob("**/*.conf")))
        # With none of them the downgrade goes ahead.
        self.log.unlink(missing_ok=True)
        self.server_run("", hotline_exists=True, version="0.52.1")
        self.assertTrue([a for a in self.actions() if a.endswith(f" {self.binary}")], self.actions())

    def test_an_old_release_is_refused_for_a_grant_written_another_way_which_a_move_removes(self):
        installed = self.high_port_installed()
        odd = installed.replace("UMask=0077\n", "UMask=0077\n  AmbientCapabilities = cap_net_bind_service\n")
        self.unit.write_text(odd)
        out = self.server_run("", hotline_exists=True, version="0.52.1", success=False)
        self.assertIn(self.refused("0.52.1", self.GRANT), out)
        self.assert_refused_unchanged(out, odd)
        # The move on the release it runs takes out every grant in the unit however written.
        self.server_run("--listen 10.0.0.5:9444 --public-url https://5.6.7.8:9444", hotline_exists=True, version=self.CLEARS)
        self.assertNotIn("ambientcapabilities", self.unit.read_text().lower())
        # And a move to 443 leaves exactly one, as the installer writes it.
        self.unit.write_text(odd)
        self.server_run("--listen 10.0.0.5:443 --public-url https://5.6.7.8 --no-letsencrypt", hotline_exists=True, version=self.CLEARS)
        self.assertEqual(self.unit.read_text().lower().count("ambientcapabilities"), 1)
        self.assertIn(self.CAPABILITY, self.unit.read_text().splitlines())

    def test_systemd_that_cannot_say_how_it_runs_the_unit_stops_every_install_before_any_change(self):
        for unit_exists, version in ((False, self.CLEARS), (True, self.CLEARS), (True, "0.52.1")):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            for before in ("SYSTEMD_FAILS=1", "systemctl() { echo LoadState=loaded; }"):
                out = self.server_run(self.LISTEN, unit_exists=unit_exists, hotline_exists=True, version=version,
                                      success=False, before=before)
                self.assertIn("systemd could not say how it runs the hotline unit (sudo systemctl show hotline), "
                              "so nothing was changed", out)
                self.assertEqual(self.actions(), [])

    def test_a_first_install_stops_where_systemd_has_a_hotline_unit_from_elsewhere(self):
        for version in (self.CLEARS, "0.52.1"):
            for before, said in (
                    ("SYSTEMD_LOAD=loaded SYSTEMD_FRAGMENT=/usr/lib/systemd/system/hotline.service",
                     "loaded: /usr/lib/systemd/system/hotline.service"),
                    ("SYSTEMD_DROPINS=/usr/lib/systemd/system/hotline.service.d/vendor.conf",
                     "not-found: /usr/lib/systemd/system/hotline.service.d/vendor.conf"),
                    ("SYSTEMD_DROPINS=/run/systemd/system/hotline.service.d/50-port.conf",
                     "not-found: /run/systemd/system/hotline.service.d/50-port.conf"),
                    ("SYSTEMD_LOAD=masked", "masked")):
                self.log.unlink(missing_ok=True)
                out = self.server_run(self.LISTEN, version=version, success=False, before=before)
                self.assertIn(f"systemd already has a hotline unit ({said}) though there is no {self.unit}; "
                              "remove it, then run the installer again", out)
                self.assertEqual(self.actions(), [])
                self.assertFalse(self.unit.exists())

    # Once a new unit is in and read, systemd says it grants the port after all: until a restore
    # has begun, or (a grant that stays) from then on too.
    def test_a_first_install_reads_who_systemd_runs_its_unit_as_before_certbot_or_a_start(self):
        # A User= drop-in with no unit of its own: systemd shows it only once the unit is there.
        self.certbot()
        for version, args in ((self.CLEARS, f"{self.PUBLIC} --letsencrypt --user agent"), ("0.52.1", self.PUBLIC)):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            self.binary.unlink(missing_ok=True)
            out = self.server_run(args, version=version, before=self.le_before() + "SYSTEMD_ORPHAN_USER=intruder\n",
                                  success=False)
            desk = "agent" if "--user agent" in args else "hotline"
            self.assertIn(f"once systemd read the unit, it was no place for Hotline {version} (systemd runs the desk as "
                          f"intruder, not {desk}), so the desk was not started", out)
            self.assertIn(f"so the unit it put in {self.unit} is taken out again", out)
            actions = self.actions()
            self.assertEqual(self.certbot_calls(), [])
            self.assertFalse([a for a in actions if "RENEWED_LINEAGE" in a or "runuser" in a or "hotline-hook" in a], actions)
            self.assertNotIn("systemctl restart hotline", actions)
            self.assertEqual(actions[-2:], [f"rm -f {self.unit}", "systemctl daemon-reload"])
            self.assertFalse(self.unit.exists())

    def test_systemd_is_read_whole_and_a_pending_reload_stops_any_rerun_before_any_change(self):
        keys = ("LoadState", "FragmentPath", "DropInPaths", "AmbientCapabilities", "ExecStart", "User", "NeedDaemonReload")
        for unit_exists in (False, True):
            for key in keys:
                if key == "ExecStart" and not unit_exists:
                    continue  # systemd shows none for a unit it does not have
                self.log.unlink(missing_ok=True)
                self.unit.unlink(missing_ok=True)
                out = self.server_run(self.LISTEN, unit_exists=unit_exists, hotline_exists=True, version=self.CLEARS,
                                      before=f'systemctl() {{ systemd_show "$@" | grep -v "^{key}="; }}', success=False)
                self.assertIn("systemd could not say how it runs the hotline unit", out, key)
                self.assertEqual(self.actions(), [], key)
        # A release with the mark too, with no certificate asked for.
        installed = self.high_port_installed()
        out = self.server_run("", hotline_exists=True, version=self.CLEARS, before="SYSTEMD_RELOAD=yes", success=False)
        self.assertIn("systemd cannot run the hotline unit as it is (systemd has not read the unit again since it "
                      "changed), so nothing was changed", out)
        self.assert_refused_unchanged(out, installed)

    def test_a_rerun_with_no_binary_to_put_back_changes_nothing(self):
        installed = self.high_port_installed()
        self.binary.unlink()
        out = self.server_run("", hotline_exists=True, version=self.CLEARS, success=False)
        self.assertIn(f"there is no {self.binary} to put back should the update fail, so nothing was changed", out)
        self.assert_refused_unchanged(out, installed)

    def test_a_first_install_whose_unit_cannot_be_taken_out_again_says_so(self):
        out = self.server_run(self.LISTEN, version=self.CLEARS, success=False,
                              before="SYSTEMD_ORPHAN_USER=intruder\n" + self.failing('"systemctl daemon-reload"', always=True))
        said = self.said(out)
        self.assertIn(f"the unit it put in {self.unit} could not be taken out again; run: sudo rm -f {self.unit} && "
                      "sudo systemctl daemon-reload", said)
        self.assertNotIn("is taken out again", out)

    def test_start_desk_is_the_only_place_the_installer_starts_the_desk(self):
        lines = INSTALL.read_text().splitlines()
        verbs = {"start", "restart", "try-restart", "reload-or-restart", "try-reload-or-restart", "condrestart", "--now"}
        starts = []
        for number, line in enumerate(lines, 1):
            if line.lstrip().startswith("#"):
                continue
            for match in re.finditer(r"(sudo )?systemctl((?:\s+[^\s;|&)}]+)+)", line):
                if match.group(1):
                    continue  # advice to the person, in a sentence
                words = [w.strip('"') for w in match.group(2).split()]
                verb_varies = words[0].startswith("$")
                if verb_varies or (verbs & set(words) and {"hotline", "hotline.service"} & set(words)):
                    starts.append((number, line.strip()))
        gate = lines.index("start_desk() {") + 1
        end = lines.index("}", gate)
        self.assertEqual(len(starts), 1, starts)
        self.assertEqual(starts[0][1], "as_root systemctl restart hotline")
        self.assertTrue(gate < starts[0][0] <= end, starts)
        # The deploy hook only asks systemd who runs the desk.
        hook = INSTALL.read_text().split("hook_text() {")[1].split("\nHOOK\n")[0]
        self.assertEqual(re.findall(r"systemctl [^\n]*", hook), ["systemctl show -p User,NeedDaemonReload hotline 2>/dev/null) || said="])

    AFTER_RELOAD = """systemctl() {{
    if [ "$1" = show ] && grep -q "^systemctl daemon-reload" "$LOG" {until}; then
        SYSTEMD_AMBIENT=cap_net_bind_service systemd_show "$@"
    else
        systemd_show "$@"
    fi
}}
"""

    def test_a_unit_systemd_reads_as_a_grant_never_gets_a_release_without_the_mark(self):
        after_reload = self.AFTER_RELOAD.format(until='&& ! grep -q "^mv -f" "$LOG"')
        said = f"once systemd read the unit, it was no place for Hotline 0.52.1 ({self.GRANT}), so the desk was not started"
        self.high_port_installed()
        self.server_install("0.25.0")

        out = self.server_run("--listen 10.0.0.5:9444 --public-url https://5.6.7.8:9444", hotline_exists=True,
                              version="0.52.1", before=after_reload, success=False)
        self.assertIn(said, out)
        self.assertIn("so the previous version and unit are back", out)
        actions = self.actions()
        self.assertFalse([a for a in actions if a.endswith(f" {self.binary}")], actions)
        self.assertNotIn(f"mv -f {self.binary}.previous {self.binary}", actions)
        self.assertLess(actions.index("systemctl daemon-reload"), actions.index(f"mv -f {self.unit}.previous {self.unit}"))
        # A first install takes its unit out again, and its binary never goes in.
        self.unit.unlink()
        self.binary.unlink()
        self.log.unlink()
        out = self.server_run(self.LISTEN, version="0.52.1", before=after_reload, success=False)
        self.assertIn(said, out)
        self.assertIn(f"so the unit it put in {self.unit} is taken out again; what went wrong is above", out)
        actions = self.actions()
        self.assertEqual(actions[-2:], [f"rm -f {self.unit}", "systemctl daemon-reload"])
        self.assertFalse([a for a in actions if str(self.binary) in a.split()], actions)
        self.assertNotIn("systemctl restart hotline", actions)
        self.assertFalse(self.unit.exists())

    def test_a_grant_that_stays_never_restarts_a_previous_release_without_the_mark_nor_says_to(self):
        # The previous desk, a release without the mark, never replaced: the grant is there before
        # and after the restore, and the restore starts nothing and says to start nothing.
        self.high_port_installed()
        self.server_install("0.25.0")
        out = self.server_run("--listen 10.0.0.5:9444 --public-url https://5.6.7.8:9444", hotline_exists=True,
                              version="0.52.1", before=self.AFTER_RELOAD.format(until=""), success=False)
        said = self.said(out)
        self.assertIn(f"once systemd read the unit, it was no place for Hotline 0.52.1 ({self.GRANT})", out)
        self.assertIn("could NOT be fully restored: its binary and unit are back, but the desk was not started, since "
                      f"{self.GRANT}." + self.HELD, said)
        self.assertNotIn("restart", said)
        actions = self.actions()
        self.assertNotIn("systemctl restart hotline", actions)
        self.assertFalse([a for a in actions if a.endswith(f" {self.binary}")], actions)
        self.assertIn(f"mv -f {self.unit}.previous {self.unit}", actions)

    def test_an_old_release_on_443_is_offered_certbot_never_its_own_certificate(self):
        self.certbot()
        self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8 --letsencrypt", before=self.le_before(),
                        version="0.53.0-beta.7")
        self.assertNotIn("--tls letsencrypt", self.exec_start()[0])
        self.assertEqual(len(self.certbot_calls()), 1)

    # -- the new desk must hold its listener before the old one is let go ------

    # Once a restore has begun (a previous file is moved back), the previous desk listens.
    RESTORED = 'grep -q "^mv -f" "$LOG"'

    def rerun_where_status_says(self, code, version, before=""):
        """A re-run on an installed server whose new desk's hotline status exits `code` every time."""
        self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443", version=version)
        self.server_install("0.25.0")
        installed = self.unit.read_text()
        self.log.unlink()
        before = f'''as_desk() {{ case "$*" in *" status") ! {self.RESTORED} || return 0; return {code} ;; esac; }}
sleep() {{ :; }}
''' + before
        out = self.server_run(f"--listen 10.0.0.5:9444 --public-url https://5.6.7.8:9444", hotline_exists=True,
                              before=before, version=version, success=code == 0)
        return out, installed

    def test_a_desk_that_never_listens_gets_its_previous_binary_and_unit_back_together(self):
        out, installed = self.rerun_where_status_says(4, self.CLEARS)
        actions = self.actions()
        self.assertIn("the desk did not start listening on 10.0.0.5:9444 with those settings, so the previous version and unit are back", out)
        for path in (self.unit, self.binary):
            self.assertIn(f"cp{' -p' if path == self.binary else ''} {path} {path}.previous", actions)
            self.assertIn(f"mv -f {path}.previous {path}", actions)
        self.assertLess(actions.index(f"cp -p {self.binary} {self.binary}.previous"),
                        next(i for i, a in enumerate(actions) if a.endswith(f" {self.binary}")))
        self.assertFalse([a for a in actions if a.startswith("rm -f") and ".previous" in a], actions)
        self.assertNotIn("is running, with the same room", out)

    def test_a_unit_systemd_refuses_is_never_installed_and_a_rerun_is_put_back(self):
        self.stub("systemd-analyze", f'echo "ANALYZE $*" >>{shlex.quote(str(self.log))}; echo "bad unit" >&2; exit 1')
        # systemd-analyze looks for the binary the unit names, so it reads the unit once one is there.
        self.binary.write_text("#!/bin/sh\n")
        self.binary.chmod(0o755)
        out = self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443", version=self.CLEARS, success=False)
        self.assertIn("systemd refused the new unit, so it was not installed", out)
        self.assertIn("bad unit", out)
        self.assertFalse(self.unit.exists() and self.unit.read_text(), "no unit is installed")
        self.assertTrue([a for a in self.actions() if a.startswith("ANALYZE verify ") and a.endswith("/unit/hotline.service")],
                        self.actions())
        # A re-run gets its previous binary and unit back.
        self.stub("systemd-analyze", "exit 0")
        self.binary.unlink()
        self.log.unlink()
        self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443")
        installed = self.unit.read_text()
        for version in (self.CLEARS, "0.26.0"):
            self.server_install("0.25.0")
            self.log.unlink()
            self.stub("systemd-analyze", "exit 1")
            out = self.server_run("--listen 10.0.0.5:9444 --public-url https://5.6.7.8:9444", hotline_exists=True,
                                  version=version, success=False)
            self.assertIn("systemd refused the new unit, so it was not installed", out)
            self.assertIn("so the previous version and unit are back", out)
            self.assertIn(f"mv -f {self.unit}.previous {self.unit}", self.actions())
            self.assertEqual(self.unit.read_text(), installed)
            # A release with the mark went in first and comes out again; one without it, which
            # goes in only after its unit, never went in.
            replaced = [a for a in self.actions() if a.endswith(f" {self.binary}")]
            self.assertEqual(bool(replaced), version == self.CLEARS, version)
            self.assertEqual(f"mv -f {self.binary}.previous {self.binary}" in self.actions(), version == self.CLEARS)

    def test_a_desk_that_listens_lets_the_previous_version_go(self):
        out, _ = self.rerun_where_status_says(0, self.CLEARS)
        actions = self.actions()
        self.assertIn(f"rm -f {self.unit}.previous", actions)
        self.assertIn(f"rm -f {self.binary}.previous", actions)
        self.assertFalse([a for a in actions if a.startswith("mv -f")], actions)

    def failing(self, command, always=False):
        """server_run's as_root, but `command` (a case pattern) fails: until a restore has
        begun, or every time when `always`."""
        fails = "return 1" if always else f"{self.RESTORED} || return 1"
        return f'''as_root() {{
    case "$1" in
        sed) "$@" ;;
        {self.SHOW}
        install) case "$*" in *" $UNIT") cp "$4" "$UNIT" ;; *" $BINARY") echo "$*" >>"$LOG"; cp "$4" "$BINARY" ;; *) echo "$*" >>"$LOG" ;; esac ;;
        *) echo "$*" >>"$LOG" ;;
    esac
    case "$*" in {command}) {fails} ;; esac
}}
'''

    def rerun_failing(self, command, always=False, before="", previous_mark=False):
        """A re-run from a desk on 9443 to 9444 in which `command` fails; its output and actions."""
        self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443", version=self.CLEARS)
        self.server_install("0.25.0", mark=previous_mark)
        self.log.unlink()
        out = self.server_run("--listen 10.0.0.5:9444 --public-url https://5.6.7.8:9444", hotline_exists=True,
                              before="sleep() { :; }\n" + self.failing(command, always) + before,
                              version=self.CLEARS, success=False)
        return out, self.actions()

    def assert_put_back(self, out, actions):
        """The previous unit and binary back, then read by systemd and restarted; no backup let go."""
        self.assertIn("the install stopped before the new desk was listening, so the previous version and unit are back; "
                      "what went wrong is above", out)
        unit = actions.index(f"mv -f {self.unit}.previous {self.unit}")
        binary = actions.index(f"mv -f {self.binary}.previous {self.binary}", unit)
        reload = actions.index("systemctl daemon-reload", binary)
        self.assertLess(reload, actions.index("systemctl restart hotline", reload))
        self.assertFalse([a for a in actions if a.startswith("rm -f") and ".previous" in a], actions)
        self.assertNotIn("is running, with the same room", out)
        self.assertNotIn("could NOT", out)

    def test_a_restart_that_fails_at_once_puts_the_previous_version_back(self):
        self.assert_put_back(*self.rerun_failing('"systemctl restart hotline"'))

    def test_a_daemon_reload_that_fails_puts_the_previous_version_back(self):
        self.assert_put_back(*self.rerun_failing('"systemctl daemon-reload"'))

    def test_a_package_that_does_not_install_puts_the_previous_version_back(self):
        self.stub("dpkg", "exit 1")
        out, actions = self.rerun_failing('*"apt-get install -y --no-install-recommends libdbus-1-3"')
        self.assert_put_back(out, actions)
        # Before the unit was ever touched: the new binary was the first change.
        self.assertTrue([a for a in actions if a.endswith(f" {self.binary}")], actions)

    def test_an_interrupted_install_puts_the_previous_version_back(self):
        # A TERM once the new binary and unit are in, before systemd has read the unit.
        out, actions = self.rerun_failing("never", before='node_setup() { grep -q "^mv -f" "$LOG" || kill -TERM $$; }\n')
        self.assert_put_back(out, actions)
        self.assertLess(next(i for i, a in enumerate(actions) if a.endswith(f" {self.binary}")),
                        actions.index(f"mv -f {self.unit}.previous {self.unit}"))

    def test_a_restore_whose_restart_fails_says_it_is_not_restored_and_fails(self):
        out, actions = self.rerun_failing('"systemctl restart hotline"', always=True)
        self.assertIn("the install stopped before the new desk was listening, and the previous version could NOT be "
                      "fully restored: its binary and unit are back, but the desk was not started, since systemd could "
                      "not start it." + self.HELD, self.said(out))
        self.assertNotIn("so the previous version and unit are back", out)

    @staticmethod
    def said(out):
        """The installer's last word, the line its failure ends on."""
        return [line for line in out.splitlines() if line.startswith("hotline: ")][-1]

    HELD = (" The previous release passes any permission to use a port below 1024 on to every program teammates "
            "run, so it must not run here until the unit and every drop-in (systemctl cat hotline shows them) give it "
            "no AmbientCapabilities, no --tls letsencrypt and no port below 1024")

    def test_a_restore_systemd_cannot_read_never_puts_the_older_binary_under_the_new_unit(self):
        out, actions = self.rerun_failing('"systemctl daemon-reload"', always=True)
        said = self.said(out)
        self.assertIn("could NOT be restored: the previous unit is back, but the previous release was not put back, "
                      f"since systemd could not say how it runs the unit, and {self.binary} is still Hotline {self.CLEARS}. "
                      f"First run: sudo rm -f {self.root}/hotline-browser && sudo systemctl daemon-reload." + self.HELD, said)
        # Nothing says to put the older binary back or start the desk before systemd is seen to be safe.
        self.assertNotIn("restart", said)
        self.assertNotIn(f"mv -f {self.binary}.previous {self.binary}", said)
        self.assertNotIn(f"mv -f {self.binary}.previous {self.binary}", actions)
        self.assertNotIn("systemctl restart hotline", actions)
        self.assertNotIn("so the previous version and unit are back", out)
        # A previous binary with the mark goes back, and is not started while systemd cannot say how.
        self.unit.unlink()
        out, actions = self.rerun_failing('"systemctl daemon-reload"', always=True, previous_mark=True)
        self.assertIn("could NOT be fully restored: its binary and unit are back, but the desk was not started, since "
                      "systemd could not say how it runs the unit.", self.said(out))
        self.assertIn(f"mv -f {self.binary}.previous {self.binary}", actions)
        self.assertNotIn("systemctl restart hotline", actions)

    def test_an_older_binary_is_never_put_back_where_systemd_grants_it_a_low_port(self):
        # A drop-in only systemd can read grants the port.
        grant = "SYSTEMD_DROPINS=/root/private/hotline.service.d/port.conf SYSTEMD_AMBIENT=cap_net_bind_service\n"
        out, actions = self.rerun_failing('"systemctl restart hotline"', before=grant)
        said = self.said(out)
        self.assertIn("could NOT be restored: the previous unit is back, but the previous release was not put back, "
                      f"since {self.GRANT}, and {self.binary} is still Hotline {self.CLEARS}.", said)
        self.assertTrue(said.endswith(self.HELD), said)
        self.assertNotIn("restart", said)
        self.assertNotIn("To finish putting it back", said)
        self.assertNotIn(f"mv -f {self.binary}.previous {self.binary}", actions)
        # A previous binary with the mark goes back all the same.
        self.unit.unlink()
        out, actions = self.rerun_failing('"systemctl restart hotline"', before=grant, previous_mark=True)
        self.assert_put_back(out, actions)

    def test_a_signal_or_failed_tidy_up_while_ending_still_puts_the_previous_version_back(self):
        # The work folder cannot be removed, and a TERM comes as it is tried.
        before = 'rm() { case "$1 $2" in "-rf $work") kill -TERM $$; return 1 ;; esac; command rm "$@"; }\n'
        self.assert_put_back(*self.rerun_failing('"systemctl restart hotline"', before=before))

    def test_a_browser_helper_a_failed_run_brought_goes_and_one_there_before_comes_back(self):
        helper = self.root / "hotline-browser"
        out, actions = self.rerun_failing('"systemctl restart hotline"')
        self.assert_put_back(out, actions)
        self.assertIn(f"rm -f {helper}", actions)
        self.assertLess(actions.index(f"mv -f {self.binary}.previous {self.binary}"), actions.index(f"rm -f {helper}"))
        self.unit.unlink()
        helper.write_text("the helper before\n")
        out, actions = self.rerun_failing('"systemctl restart hotline"')
        self.assertIn(f"mv -f {helper}.previous {helper}", actions)
        self.assertNotIn(f"rm -f {helper}", actions)

    def test_a_release_without_the_mark_is_refused_before_any_change_where_ss_cannot_show_it_listening(self):
        refused = ("the installer can tell a desk of Hotline 0.52.1 is up only by ss seeing it hold its port, and here "
                   "there is no ss or no port to look at; install ss (iproute2), or a later release")
        installed = self.high_port_installed()
        # No port in the unit systemd has loaded.
        out = self.server_run("", hotline_exists=True, version="0.52.1", success=False,
                              before="SYSTEMD_EXEC='/usr/local/bin/hotline serve --store file'")
        self.assertIn(refused, out)
        self.assert_refused_unchanged(out, installed)
        # No ss, on a re-run or a first install.
        (self.bin / "ss").unlink()
        if shutil.which("ss", path="/usr/bin:/bin"):
            self.skipTest("this machine has ss in /usr/bin or /bin")
        out = self.server_run("", hotline_exists=True, version="0.52.1", success=False)
        self.assertIn(refused, out)
        self.assert_refused_unchanged(out, installed)
        self.unit.unlink()
        out = self.server_run(self.LISTEN, version="0.52.1", success=False)
        self.assertIn(refused, out)
        self.assertEqual(self.actions(), [])
        self.assertFalse(self.unit.exists())
        # And nothing without ss, or without a port, counts as the desk holding it.
        self.run_shell("as_root() { echo 4242; }; ! owns_port 9443")
        self.stub("ss", 'echo "LISTEN 0 4096 10.0.0.5:9443 0.0.0.0:* users:((\\"hotline\\",pid=4242,fd=9))"')
        self.run_shell("as_root() { case $1 in ss) shift; ss \"$@\" ;; *) echo 4242 ;; esac; }; owns_port 9443 && ! owns_port ''")

    def test_a_status_that_fails_keeps_the_backups_even_when_ss_says_the_port_is_held(self):
        # owns_port says yes, but a release with the mark is judged by hotline status alone.
        out, _ = self.rerun_where_status_says(1, self.CLEARS)
        actions = self.actions()
        self.assertIn("the desk did not start listening on 10.0.0.5:9444 with those settings, so the previous version and unit are back", out)
        self.assertFalse([a for a in actions if a.startswith("rm -f") and ".previous" in a], actions)
        self.assertIn(f"mv -f {self.binary}.previous {self.binary}", actions)
        # And a restored desk whose status fails too is said not to be back.
        self.log.unlink()
        self.server_install("0.25.0")
        before = '''as_desk() { case "$*" in *" status") return 1 ;; esac; }
sleep() { :; }
'''
        out = self.server_run("--listen 10.0.0.5:9445 --public-url https://5.6.7.8:9445", hotline_exists=True,
                              before=before, version=self.CLEARS, success=False)
        self.assertIn("could NOT be restored: the previous binary and unit are back, but the desk did not start "
                      "listening again; its log is above." + self.HELD, out)
        self.assertNotIn("restart hotline", self.said(out))

    def test_an_older_desk_is_asked_of_ss_and_one_that_does_not_hold_its_port_is_put_back(self):
        self.server_run("--listen 10.0.0.5:9443 --public-url https://5.6.7.8:9443")
        self.server_install("0.25.0")
        self.log.unlink()
        # Another program has 9444; the previous desk, once back, has its own port.
        self.stub("ss", f'grep -q "^mv -f" {shlex.quote(str(self.log))} && echo "pid=4242," || echo "LISTEN 0 4096 10.0.0.5:9444 0.0.0.0:* users:((\\"other\\",pid=77,fd=3))"')
        before = '''sleep() { :; }
unset -f owns_port
. "$FUNCTIONS_OWNS_PORT"
as_root() {
    case "$1" in
        systemctl) case "$*" in *MainPID*) echo 4242 ;; *" show "*) "$@"; return ;; esac; echo "$*" >>"$LOG" ;;

        ss) shift; ss "$@" ;;
        install) case "$*" in *" $UNIT") cp "$4" "$UNIT" ;; *" $BINARY") echo "$*" >>"$LOG"; cp "$4" "$BINARY" ;; *) echo "$*" >>"$LOG" ;; esac ;;
        *) echo "$*" >>"$LOG" ;;
    esac
}
'''
        source = INSTALL.read_text()
        owns = source[source.index("owns_port() {"):source.index("# Whether the desk is up")]
        (self.root / "owns.sh").write_text(owns)
        before = before.replace('"$FUNCTIONS_OWNS_PORT"', shlex.quote(str(self.root / "owns.sh")))
        out = self.server_run("--listen 10.0.0.5:9444 --public-url https://5.6.7.8:9444", hotline_exists=True,
                              before=before, success=False)
        self.assertIn("so the previous version and unit are back", out)
        # The desk's own pid there is enough.
        self.server_install("0.25.0")
        self.log.unlink()
        self.stub("ss", 'echo "LISTEN 0 4096 10.0.0.5:9444 0.0.0.0:* users:((\\"hotline\\",pid=4242,fd=9))"')
        self.server_run("--listen 10.0.0.5:9444 --public-url https://5.6.7.8:9444", hotline_exists=True, before=before)
        self.assertIn(f"rm -f {self.unit}.previous", self.actions())

    # -- addresses are read strictly before anything changes --------------------

    def test_listen_and_public_url_are_read_strictly_and_canonically(self):
        cases = {
            ("url", "HTTPS://Desk.Example.COM.:443/"): "https://desk.example.com",
            ("url", "https://[::FFFF:5.6.7.8]:9443/room/"): "https://5.6.7.8:9443/room",
            ("url", "https://[2606:4700::1111]:443"): "https://[2606:4700::1111]",
            ("url", "https://5.6.7.8:9443/a/b"): "https://5.6.7.8:9443/a/b",
            ("listen", "10.0.0.5:443"): "10.0.0.5:443",
            ("listen", "[2001:DB8::5]:9443"): "[2001:db8::5]:9443",
            ("host", "[FD00::1]"): "fd00::1",
        }
        for (kind, value), canonical in cases.items():
            self.assertEqual(self.run_shell(f"canonical {kind} {shlex.quote(value)}").strip(), canonical, value)
        refused = [
            ("url", "https://desk|x.example"), ("url", "https://desk.example&x"), ("url", "https://desk.example/a\nb"),
            ("url", "https://desk example"), ("url", "https://desk.example\\x"), ("url", "https://desk.example;id"),
            ("url", "https://desk.example'x"), ('url', 'https://desk.example"x'), ("url", "https://user@desk.example"),
            ("url", "https://desk.example/?q=1"), ("url", "https://desk.example\r"), ("url", "http://desk.example"),
            ("url", "https://" + "a" * 64 + ".example"), ("url", "https://desk.example#top"), ("url", "https://desk.example:"),
            ("url", "https://desk.example:70000"), ("url", "https://1.2.3"), ("url", "https://desk.123"), ("url", "https://[1::2::3]"),
            ("url", "https://-desk.example"), ("url", "https://desk.example:443x"), ("url", "https://desk.é.example"),
            ("listen", "0.0.0.0:443"), ("listen", "[::]:443"), ("listen", "[::ffff:10.0.0.5]:443"), ("listen", "10.0.0.5"),
            ("listen", "10.0.0.5:0"), ("listen", "010.0.0.5:443"), ("listen", "desk.example:443"), ("listen", "10.0.0.5:443|x"),
            ("listen", "224.0.0.1:443"), ("listen", "[fe80::1%eth0]:443"), ("listen", "10.0.0.5:443\nExecStartPre=/bin/sh"),
        ]
        for kind, value in refused:
            self.assertEqual(self.run_shell(f"canonical {kind} {shlex.quote(value)} || echo REFUSED").strip(), "REFUSED", value)

    def test_a_malformed_flag_is_refused_before_anything_is_downloaded_or_changed(self):
        for args in ("--listen '10.0.0.5:443|x' --public-url https://5.6.7.8",
                     "--listen 10.0.0.5:443 --public-url 'https://5.6.7.8/x&y'",
                     "--listen 10.0.0.5:443 --public-url \"$(printf 'https://5.6.7.8\\nExecStartPre=/bin/sh')\"",
                     "--listen 0.0.0.0:443 --public-url https://5.6.7.8",
                     "--listen 10.0.0.5:443 --public-url https://u@5.6.7.8"):
            self.log.unlink(missing_ok=True)
            out = self.server_run(args, success=False, version=self.CLEARS)
            self.assertRegex(out, "--listen takes one IP address|--public-url takes https://")
            self.assertNotIn("Downloading", out)
            self.assertEqual(self.actions(), [])
            self.assertFalse(self.unit.exists())

    def test_a_malformed_answer_at_a_terminal_is_refused_before_anything_changes(self):
        for listen, url in (("10.0.0.5:443;reboot", "https://5.6.7.8"), ("10.0.0.5:443", "https://5.6.7.8/|x")):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            before = f'''has_tty() {{ return 0; }}
ask() {{ echo "PROMPT $1" >>"$LOG"; case "$1" in Listen*) answer={shlex.quote(listen)} ;; Phones*) answer={shlex.quote(url)} ;; *) answer=n ;; esac; }}
'''
            out = self.server_run("", before=before, success=False, version=self.CLEARS)
            self.assertIn("is not", out)
            self.assertEqual([a for a in self.actions() if not a.startswith("PROMPT")], [])
            self.assertFalse(self.unit.exists())

    def test_the_unit_is_canonical_whatever_case_and_dots_were_typed(self):
        self.server_run("--listen 10.0.0.5:9443 --public-url HTTPS://Desk.Hotline-Test.NET.:9443/Room/")
        self.assertEqual(self.exec_start(), [
            "ExecStart=/usr/local/bin/hotline serve --store file --listen 10.0.0.5:9443 --public-url https://desk.hotline-test.net:9443/Room"])

    def test_hosts_are_judged_as_the_desk_judges_them(self):
        # As remote/letsencrypt.rs's check_public: case and one trailing dot aside, and an IPv4
        # address written as IPv6 by its IPv4.
        cases = {"DESK.LOCAL.": "private", "Desk.Hotline-Test.NET.": "name", "::FFFF:10.0.0.1": "private",
                 "::ffff:5.6.7.8": "ip", "100.64.0.1": "private", "[FD00::1]": "private", "fc::1": "ip",
                 "FE80::1": "private", "ff02::1": "private", "2001:DB8::1": "private", "5.6.7.8.": "ip",
                 "desk": "private", "localhost.": "private", "not a host": "private"}
        body = "".join(f"address_kind {shlex.quote(h)}\n" for h in cases)
        self.assertEqual(self.run_shell(body).split(), list(cases.values()))

    def test_ports_are_read_from_urls_with_443_when_none_is_named(self):
        out = self.run_shell("for u in https://h https://h/x https://h:9443/x https://[::1] https://[::1]:8443/x; do url_port $u; done")
        self.assertEqual(out.split(), ["443", "443", "9443", "443", "8443"])

    # -- Node.js for Claude Code and Codex --------------------------------------

    NODE_INSTALL = "env DEBIAN_FRONTEND=noninteractive apt-get install -y nodejs npm"

    def node_run(self, args, node="", candidate="22.22.0+dfsg-1", answer=None, success=True, **kwargs):
        """server() where the desk's PATH finds Node.js `node` (a major version, or nothing), and apt offers `candidate`."""
        self.stub("apt-cache", f'echo "  Installed: (none)"; echo "  Candidate: {candidate}"')
        state = self.root / "node-version"
        state.write_text(node)
        before = f'''service_node() {{ unit_path=/usr/bin; cat {shlex.quote(str(state))}; }}
package_install() {{ as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y "$@" && echo 22 >{shlex.quote(str(state))}; }}
'''
        if answer is not None:
            before += f'has_tty() {{ return 0; }}; ask() {{ echo "PROMPT $1" >>"$LOG"; case "$1" in *Node*) answer={answer} ;; *) answer=n ;; esac; }}\n'
        return self.server_run(args, before=before, success=success, **kwargs)

    def node_prompts(self):
        return [a for a in self.actions() if a.startswith("PROMPT") and "Node" in a]

    def test_a_desk_that_finds_node_22_is_not_asked_about_it(self):
        out = self.node_run(self.LISTEN, node="22", answer="y")
        self.assertEqual(self.node_prompts(), [])
        self.assertNotIn("Claude Code and Codex need Node.js", out)
        self.assertNotIn(self.NODE_INSTALL, self.actions())

    def test_a_desk_without_node_is_offered_the_systems_package_and_yes_installs_it_before_the_desk_starts(self):
        out = self.node_run(self.LISTEN, answer="y")
        self.assertIn("Claude Code and Codex need Node.js 22 or later, and the desk's PATH has none.", out)
        self.assertEqual(self.node_prompts(), ["PROMPT Install Node.js now? y/n"])
        actions = self.actions()
        self.assertIn(self.NODE_INSTALL, actions)
        self.assertLess(actions.index(self.NODE_INSTALL), next(i for i, a in enumerate(actions) if "systemctl restart hotline" in a))
        self.assertNotIn("no npx", out)

    def test_no_says_in_one_line_how_to_add_node_later(self):
        for args, answer in ((self.LISTEN, "n"), (self.LISTEN, None), (f"{self.LISTEN} --no-node", "y")):
            self.log.unlink(missing_ok=True)
            self.unit.unlink(missing_ok=True)
            out = self.node_run(args, answer=answer)
            self.assertNotIn(self.NODE_INSTALL, self.actions())
            if "--no-node" in args:
                self.assertNotIn("Node.js", out)
                self.assertEqual(self.node_prompts(), [])
            else:
                self.assertIn("To add it later, install Node.js 22 or later", out)

    def test_a_package_too_old_for_claudes_adapter_is_not_installed_and_nodesource_is_named(self):
        out = self.node_run(f"{self.LISTEN} --node", node="18", candidate="18.19.1+dfsg-6ubuntu5")
        self.assertIn("the desk's PATH has Node.js 18.", out)
        self.assertIn("This system's Node.js package is 18.19.1, older than 22.", out)
        self.assertIn("curl -fsSL https://deb.nodesource.com/setup_24.x | sudo -E bash - && sudo apt-get install -y nodejs", out)
        self.assertNotIn(self.NODE_INSTALL, self.actions())
        self.assertTrue(any("systemctl restart hotline" in a for a in self.actions()))

    def test_an_installed_desk_gets_node_only_when_asked(self):
        out = self.node_run("", answer="y", unit_exists=True, hotline_exists=True)
        self.assertEqual(self.node_prompts(), [])
        self.assertIn("To add it later", out)
        self.log.unlink()
        self.node_run("--node", unit_exists=True, hotline_exists=True)
        self.assertIn(self.NODE_INSTALL, self.actions())

    def test_a_relay_runs_no_agents_and_needs_no_node(self):
        out = self.node_run(f"--relay {self.LISTEN}", answer="y")
        self.assertNotIn("Node.js", out)
        out = self.node_run(f"--relay {self.LISTEN} --node", success=False)
        self.assertIn("leave out --node", out)

    def test_node_is_looked_for_on_the_units_path_and_asked_as_the_desks_user(self):
        first, second = self.root / "first", self.root / "second"
        for folder in (first, second):
            folder.mkdir()
        for name, body in (("npx", "exit 0"), ("node", "echo v24.3.0")):
            (second / name).write_text(f"#!/bin/sh\n{body}\n")
            (second / name).chmod(0o755)
        self.unit.write_text(f"Environment=PATH={first}:{second}:/nonexistent\n")
        out = self.run_shell('as_desk() { echo "AS_DESK $1" >>"$LOG"; "$@"; }; echo "found $(service_node)"')
        self.assertIn("found 24", out)
        self.assertEqual(self.actions(), [f"AS_DESK {second}/node"])
        (second / "npx").unlink()
        self.assertIn("found \n", self.run_shell('as_desk() { "$@"; }; echo "found $(service_node)"'))

    def test_help_lists_user_and_the_desktop_install_refuses_it(self):
        self.assertIn("--user NAME", self.run_shell("main --help"))
        self.assertIn("--relay", self.run_shell("main --help"))
        self.assertIn("--browser", self.run_shell("main --help"))
        for args in ("--user agent", "--relay", "--browser", "--letsencrypt", "--node"):
            out = self.run_shell(f"main {args}", success=False)
            self.assertIn("are for --server", out)
            self.assertEqual(self.actions(), [])

    def test_pipe_to_sh_help(self):
        result = subprocess.run(["sh", "-s", "--", "--help"], input=INSTALL.read_text(),
                                text=True, capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0)
        self.assertIn("--force", result.stdout)
        self.assertIn("--yes", result.stdout)


if __name__ == "__main__":
    unittest.main()

"""Isolated tests; no network, privilege escalation, or live service access.
Run: python3 -m unittest discover -s site/tests -v
"""
import hashlib
import io
import os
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
        source = INSTALL.read_text().removesuffix('main "$@"\n')
        self.assertNotIn('\nmain "$@"', source)
        source = source.replace("$HOME/Applications", "__HOME_APPS__")
        source = source.replace("/Applications", str(self.applications))
        source = source.replace("__HOME_APPS__", "$HOME/Applications")
        source = source.replace("/usr/libexec/PlistBuddy", str(self.bin / "PlistBuddy"))
        source = source.replace("/proc/", str(self.root / "proc") + "/")
        self.source = self.root / "functions.sh"
        self.source.write_text(source)

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def server_install(self, version="0.25.0", supports_version=True):
        self.unit.touch()
        self.binary.write_text("#!/bin/sh\n" + (f"echo 'hotline {version}'\n" if supports_version else "exit 2\n"))
        self.binary.chmod(0o755)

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
    MANAGERS = ("apt-get", "apt", "dpkg", "dnf", "yum", "zypper", "rpm")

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
    printf '%s\\n' "$*" >>"$LOG"
}}
as_desk() {{ return 0; }}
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
        self.stub("systemctl", '[ "$*" = "show -p User --value hotline" ] && echo agent')
        self.stub("sudo", f'echo "sudo $*" >>{shlex.quote(str(self.log))}')
        self.run_shell('as_desk hotline status')
        self.assertEqual(self.actions(), [f"sudo -u agent env HOTLINE_DATA_DIR={self.room} hotline status"])
        self.log.unlink()
        self.stub("systemctl", "exit 1")
        self.run_shell('as_desk hotline status')
        self.assertEqual(self.actions(), [f"sudo -u hotline env HOTLINE_DATA_DIR={self.room} hotline status"])
        # No system bus, so systemctl answers nobody but root: the unit says who.
        self.log.unlink()
        self.unit.write_text("[Service]\nUser=agent\n")
        self.run_shell('as_desk hotline status')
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
        self.run_shell(f'''
as_root() {{ "$@"; }}
run_unit_as agent staff /home/agent
''')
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
        out = self.run_shell('as_root() { "$@"; }; run_unit_as agent agent /home/agent', success=False)
        self.assertIn("could not set Group=agent", out)

    PACKAGING = INSTALL.parents[2] / "packaging"

    def server_run(self, args, sudo_user=None, unit_exists=False, hotline_exists=False, success=True, home=None, alone=False,
                   installed_unit="hotline.service", before=""):
        """The real server() over a real archive, with privileged commands logged instead of run."""
        directory = "hotline-server_0.26.0_linux_x86_64"
        archive = self.root / (directory + ".tar.gz")
        with tarfile.open(archive, "w:gz") as tar:
            for name, data in (("hotline", b"binary\n"), ("hotline-browser", b"helper\n"),
                               ("hotline.service", (self.PACKAGING / "hotline.service").read_bytes()),
                               ("hotline-relay.service", (self.PACKAGING / "hotline-relay.service").read_bytes())):
                entry = tarfile.TarInfo(f"{directory}/{name}")
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
        (self.root / "checksums.txt").write_text(f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {archive.name}\n")
        if unit_exists:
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
        install) case "$*" in *" $UNIT") cp "$4" "$UNIT" ;; *) echo "$*" >>"$LOG" ;; esac ;;
        *) echo "$*" >>"$LOG" ;;
    esac
}}
as_desk() {{ return 0; }}
desk_user() {{ sed -n 's/^User=//p' "$UNIT"; }}
{f"SUDO_USER={shlex.quote(sudo_user)}" if sudo_user else "unset SUDO_USER"}
{before}
main --server --version 0.26.0 --yes {args}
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
        self.assertIn("enable --now hotline", "\n".join(actions))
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
        self.assertLess(actions.index(self.BROWSER), next(i for i, a in enumerate(actions) if "enable --now hotline" in a))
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
        self.assertLess(dbus, next(i for i, a in enumerate(actions) if "enable --now hotline" in a))

    def test_an_installed_server_gets_the_browser_on_a_rerun_with_browser(self):
        self.server_run("--browser", unit_exists=True, hotline_exists=True)
        self.assertIn(self.BROWSER, self.actions())

    def test_an_up_to_date_server_gets_the_browser_on_a_rerun_with_browser_without_force(self):
        # The harness already puts uname and apt-get on PATH; a `command`
        # stub that calls `builtin` is bash-only and fails under dash.
        before = 'installed_version() { installed=1; current=0.26.0; }; helper_missing() { return 1; }'
        out = self.server_run("--browser", unit_exists=True, hotline_exists=True, before=before)
        actions = self.actions()
        self.assertIn(self.BROWSER, actions)
        self.assertIn("systemctl restart hotline", actions)
        self.assertIn("The browser is added", out)
        self.assertFalse([a for a in actions if "/usr/local/bin/hotline " in a + " "], actions)

    def test_an_up_to_date_server_missing_the_helper_is_reinstalled_with_browser(self):
        # Updated by an older `hotline update`, which replaced only `hotline`.
        before = 'installed_version() { installed=1; current=0.26.0; }; helper_missing() { return 0; }'
        out = self.server_run("--browser", unit_exists=True, hotline_exists=True, before=before)
        actions = self.actions()
        self.assertNotIn("Already up to date", out)
        self.assertTrue(any(a.endswith("hotline-browser /usr/local/bin/hotline-browser") for a in actions), actions)
        self.assertIn(self.BROWSER, actions)

    def test_an_up_to_date_server_without_browser_stays_as_it_is(self):
        before = 'installed_version() { installed=1; current=0.26.0; }'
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

    def test_help_lists_user_and_the_desktop_install_refuses_it(self):
        self.assertIn("--user NAME", self.run_shell("main --help"))
        self.assertIn("--relay", self.run_shell("main --help"))
        self.assertIn("--browser", self.run_shell("main --help"))
        for args in ("--user agent", "--relay", "--browser"):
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

"""Real-image controls for the nested Niri smoke's rendered-content check.

No compositor is launched. The valid blank fixtures deliberately exceed the old
1000-byte screenshot criterion, so a live but blank webview cannot pass merely
because a screenshot file was produced. ImageMagick must actually decode them.
"""
import binascii
import re
import importlib.util
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest
import zlib


SPEC = importlib.util.spec_from_file_location(
    "agentview_niri_smoke", Path(__file__).resolve().parents[1] / "scripts/niri-smoke.py")
SMOKE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SMOKE)


def theme_token(theme, name):
    """The last value of a custom property in ui/terminal.css's :root[data-theme=<theme>] blocks (the one the cascade uses)."""
    css = (Path(__file__).resolve().parents[1] / "ui/terminal.css").read_text()
    values = []
    for block in re.findall(r":root\[data-theme=" + theme + r"\]\{([^}]*)\}", css):
        values += re.findall(r"(?:^|;)" + re.escape(name) + r":(#[0-9a-fA-F]{6})", block)
    if not values:
        raise AssertionError(f"{name} for the {theme} theme not found in ui/terminal.css")
    return values[-1].lower()


def rgb(hex_colour):
    return tuple(int(hex_colour[i:i + 2], 16) for i in (1, 3, 5))


def png_fixture(width, height, pixel, rgba=False):
    """Small PNG with stored compression: blank fixtures stay above 1 KB."""
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            rows.extend(pixel(x, y))

    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data +
                struct.pack(">I", binascii.crc32(kind + data) & 0xffffffff))

    return (b"\x89PNG\r\n\x1a\n" +
            chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6 if rgba else 2, 0, 0, 0)) +
            chunk(b"IDAT", zlib.compress(rows, level=0)) + chunk(b"IEND", b""))


class ThemeTokens(unittest.TestCase):
    """Needs no ImageMagick, so it runs wherever the unit tests run."""

    def test_check_colours_are_the_app_theme_tokens(self):
        # A theme change must fail here, not in the release workflow's smoke test.
        for theme in ("dark", "light"):
            self.assertEqual(SMOKE.ACCENT[theme], theme_token(theme, "--accent"), theme)
            self.assertEqual(SMOKE.BACKGROUND[theme], theme_token(theme, "--bg"), theme)


@unittest.skipUnless(shutil.which("magick"),
                     "ImageMagick is unavailable; run real-pixel smoke controls inside nix develop")
class RenderControls(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="agentview-render-control-")
        self.addCleanup(scratch.cleanup)
        self.directory = Path(scratch.name)

    def fixture(self, name, pixel, rgba=False):
        path = self.directory / name
        path.write_bytes(png_fixture(192, 128, pixel, rgba))
        self.assertGreater(path.stat().st_size, 1000,
                           "Control must satisfy the obsolete screenshot-size criterion")
        return path

    def test_dark_blank_window_is_rejected(self):
        blank = self.fixture("dark.png", lambda x, y: (16, 16, 18))
        with self.assertRaises(RuntimeError):
            SMOKE.check_render(blank)

    def test_white_blank_webview_is_rejected(self):
        blank = self.fixture("white.png", lambda x, y: (255, 255, 255))
        with self.assertRaises(RuntimeError):
            SMOKE.check_render(blank)

    def test_opaque_rgba_dark_blank_is_rejected(self):
        blank = self.fixture("rgba-dark.png", lambda x, y: (16, 16, 18, 255), rgba=True)
        with self.assertRaises(RuntimeError):
            SMOKE.check_render(blank)

    def test_opaque_rgba_white_blank_is_rejected(self):
        blank = self.fixture("rgba-white.png", lambda x, y: (255, 255, 255, 255), rgba=True)
        with self.assertRaises(RuntimeError):
            SMOKE.check_render(blank)

    def test_invisible_accent_pixels_do_not_count_as_rendered_content(self):
        invisible = self.fixture("invisible-accent.png", lambda x, y: (*rgb(SMOKE.ACCENT["dark"]), 0), rgba=True)
        with self.assertRaises(RuntimeError):
            SMOKE.check_render(invisible)

    def test_workspace_accent_frame_is_accepted(self):
        def workspace(x, y):
            # An accent panel header and border against the dark workspace surface.
            accent = rgb(SMOKE.ACCENT["dark"])
            if 24 <= x < 168 and (24 <= y < 32 or 96 <= y < 100):
                return accent
            if 24 <= y < 100 and (24 <= x < 28 or 164 <= x < 168):
                return accent
            return rgb(SMOKE.BACKGROUND["dark"])

        frame = self.fixture("workspace-frame.png", workspace)
        self.assertGreater(SMOKE.check_render(frame), 0)
        rgba_frame = self.fixture("rgba-workspace-frame.png",
                                  lambda x, y: (*workspace(x, y), 255), rgba=True)
        self.assertGreater(SMOKE.check_render(rgba_frame), 0)

    def test_light_accent_is_accepted(self):
        frame=self.fixture("light-frame.png",lambda x,y:rgb(SMOKE.ACCENT["light"]) if 24<=x<168 and 24<=y<32 else rgb(SMOKE.BACKGROUND["light"]))
        self.assertGreater(SMOKE.check_render(frame,theme="light"),0)
        with self.assertRaises(RuntimeError):SMOKE.check_render(frame,theme="dark")

    def test_old_cyan_accent_no_longer_passes(self):
        # The dark theme's accent before 0.2.0; the app no longer draws its frames in it.
        frame=self.fixture("old-cyan.png",lambda x,y:(102,217,239) if 24<=x<168 and 24<=y<32 else rgb(SMOKE.BACKGROUND["dark"]))
        with self.assertRaises(RuntimeError):SMOKE.check_render(frame)


    def test_neutral_compositor_focus_ring_does_not_pass_a_blank_webview(self):
        frame=self.fixture("focus-ring.png",lambda x,y:(123,132,150) if x<4 or x>=188 or y<4 or y>=124 else (27,29,30))
        with self.assertRaises(RuntimeError):SMOKE.check_render(frame)

    def test_solid_accent_blank_window_is_rejected(self):
        blank=self.fixture("accent-blank.png",lambda x,y:rgb(SMOKE.ACCENT["dark"]))
        with self.assertRaises(RuntimeError):SMOKE.check_render(blank)

    def test_malformed_image_is_rejected_by_decoder(self):
        malformed = self.directory / "malformed.png"
        malformed.write_bytes(b"This is not a PNG image.\n" * 64)
        self.assertGreater(malformed.stat().st_size, 1000)
        with self.assertRaises(subprocess.CalledProcessError):
            SMOKE.check_render(malformed)


if __name__ == "__main__":
    unittest.main()

"""Validate local links and assets on the landing page against the built site."""
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urljoin, urlsplit


class References(HTMLParser):
    def __init__(self):
        super().__init__()
        self.urls = []
        self.ids = set()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        self.ids.add(attrs.get("id"))
        self.urls.extend(attrs[key] for key in ("href", "src", "poster") if attrs.get(key))
        if attrs.get("srcset"):
            self.urls.extend(entry.split()[0] for entry in attrs["srcset"].split(",") if entry.strip())


def missing(root):
    page = References()
    page.feed((root / "index.html").read_text())
    for ref in sorted(set(page.urls)):
        url = urlsplit(urljoin("https://hotline.dev/", ref))
        if url.scheme not in ("http", "https") or url.hostname != "hotline.dev":
            continue
        path = root / unquote(url.path).lstrip("/")
        if path.is_dir():
            path = path / "index.html"
        if not path.is_file() or (url.path == "/" and url.fragment and unquote(url.fragment) not in page.ids):
            yield ref


if __name__ == "__main__":
    absent = list(missing(Path("site/public")))
    if absent:
        raise SystemExit("Unresolved landing-page references:\n" + "\n".join(absent))

# find_nam_captures(q) (nam.md 3.4, services.md 3.10): TONE3000 first, then the web search, the
# result extraction, the direct links and the answer. Used by `nam search` (on a worker) and by
# the LLM tool and automatic research. No HTML or JSON input may make this fail other than
# with the messages below: every scan is bounded by the text and never indexes past it.

from worker import Job
from num import nbytes, lower
from http import Seam, get_text, body_error_detail
from http_text import (
    entity_decode, percent_decode, strip_tags, query_encode, find_from, clean, url_scheme_host,
)
from tone3000 import TokenEnv, t3k_search, unix_now

comptime UDDG_PREFIXES = 4


struct Link(Copyable, Movable):
    var title: String
    var url: String

    def __init__(out self, title: String, url: String):
        self.title = title
        self.url = url


def _has_url(xs: List[Link], u: String) -> Bool:
    for x in xs:
        if x.url == u:
            return True
    return False


def extract_results(html: String) -> List[Link]:
    """3.4 step 3: at most 8 results."""
    var out = List[Link]()
    var pos = 0
    var n = nbytes(html)
    while len(out) < 8:
        var h = find_from(html, "href=\"", pos)
        if h < 0:
            break
        var s = h + 6
        var q = find_from(html, "\"", s)
        if q < 0:
            break
        pos = q + 1
        var href = entity_decode(String(html[byte=s:q]))
        var url = href
        var prefixes: List[String] = ["//duckduckgo.com/l/?", "https://duckduckgo.com/l/?", "http://duckduckgo.com/l/?", "/l/?"]
        for p in prefixes:
            if href.startswith(p):
                var rest = String(href[byte=nbytes(p):nbytes(href)])
                for part in rest.split("&"):
                    var ps = String(part)
                    if ps.startswith("uddg="):
                        url = percent_decode(String(ps[byte=5:nbytes(ps)]))
                        break
                break
        if not (url.startswith("https://") or url.startswith("http://")):
            continue
        if _has_url(out, url):
            continue
        var title = String()
        var gt = find_from(html, ">", q + 1)
        if gt >= 0:
            var end = find_from(html, "</a>", gt + 1)
            if end >= 0:
                title = strip_tags(String(html[byte=gt + 1:end]))
        if nbytes(title) == 0:
            title = url
        var l = lower(url + " " + title)
        if l.find(".nam") >= 0 or l.find("neural amp modeler") >= 0 or l.find("tonehunt") >= 0 or l.find("nam capture") >= 0:
            out.append(Link(title, url))
    _ = n
    return out^


def _last_segment(u: String) -> String:
    var b = u.as_bytes()
    var last = -1
    for i in range(len(b)):
        if b[i] == 47:
            last = i
    return String(u[byte=last + 1:nbytes(u)])


def extract_page_links(page_url: String, html: String) -> List[Link]:
    """3.4 step 4: at most 4 `.nam` links from a result page."""
    var out = List[Link]()
    var pos = 0
    var origin = url_scheme_host(page_url)
    while len(out) < 4:
        var h = find_from(html, "href=\"", pos)
        if h < 0:
            break
        var s = h + 6
        var q = find_from(html, "\"", s)
        if q < 0:
            break
        pos = q + 1
        var href = entity_decode(String(html[byte=s:q]))
        var abs_url: String
        if href.startswith("https://") or href.startswith("http://"):
            abs_url = href
        elif href.startswith("//"):
            abs_url = "https:" + href
        elif href.startswith("/"):
            if nbytes(origin) == 0:
                continue
            abs_url = origin + href
        else:
            continue
        if lower(abs_url).find(".nam") < 0:
            continue
        if _has_url(out, abs_url):
            continue
        var title = percent_decode(_last_segment(abs_url))
        if nbytes(title) == 0:
            title = String("NAM download")
        out.append(Link(title, abs_url))
    return out^


def no_results_message(q: String) -> String:
    return "No NAM capture links were found for `" + q + "`. Try a more specific query such as `Mesa Mark IIC+ NAM`, `5150 NAM`, or paste a direct .nam URL and run `nam import URL as name`."


def answer_text(q: String, direct: List[Link], results: List[Link]) -> String:
    """3.4 step 5."""
    var all = List[Link]()
    for d in direct:
        if not _has_url(all, d.url):
            all.append(d.copy())
    for r in results:
        if not _has_url(all, r.url):
            all.append(r.copy())
    if len(all) == 0:
        return no_results_message(q)
    var s = "Real search results for `" + q + "`:\nUse a direct .nam URL with `nam import URL as name`; if a result is a page, open it and copy the .nam download URL."
    for i in range(len(all)):
        s += "\n" + String(i + 1) + ". " + all[i].title + " — " + all[i].url
    return s


def find_nam_captures(seam: Seam, te: TokenEnv, q: String, mut ok: Bool) -> String:
    """The answer text (ok True) or the error text without `✗ ` (ok False)."""
    ok = False
    var t3 = False
    var t = t3k_search(seam, te, q, unix_now(), t3)
    if t3:
        ok = True
        return t
    var url = "https://duckduckgo.com/html/?q=" + query_encode(q + " Neural Amp Modeler NAM capture download")
    var resp = get_text(seam, url, List[String](), 20)
    if nbytes(resp.transport_err) > 0:
        return "NAM search failed for `" + q + "`: " + resp.transport_err + "; check your network connection, or paste a direct .nam URL and run `nam import URL as name`"
    if resp.over:
        return "NAM search response could not be read: response larger than 4 MiB; paste a direct .nam URL and run `nam import URL as name`"
    if not resp.ok():
        return "NAM search HTTP " + String(resp.status) + " for `" + q + "`: " + clean(body_error_detail(resp.body)) + "; try a different query, or paste a direct .nam URL and run `nam import URL as name`"
    var results = extract_results(resp.text())
    var direct = List[Link]()
    for r in results:
        if lower(r.url).find(".nam") >= 0:
            direct.append(r.copy())
    var pages = 0
    for r in results:
        if pages >= 4:
            break
        if lower(r.url).find(".nam") >= 0:
            continue
        pages += 1
        if len(direct) >= 8:
            break
        var pr = get_text(seam, r.url, List[String](), 10)
        if not pr.ok():
            continue
        for l in extract_page_links(r.url, pr.text()):
            if not _has_url(direct, l.url):
                direct.append(l.copy())
    ok = True
    return answer_text(q, direct, results)


def search_crash_message(q: String) -> String:
    return "NAM search failed for `" + q + "`: the search stopped unexpectedly; check your network connection, or paste a direct .nam URL and run `nam import URL as name`"


struct SearchJob(Job):
    """`nam search q` on a worker (nam.md 1.3: never on the UI thread)."""
    var seam: Seam
    var te: TokenEnv
    var query: String
    var ok: Bool
    var text: String

    def __init__(out self, seam: Seam, te: TokenEnv, query: String):
        self.seam = seam.copy()
        self.te = te.copy()
        self.query = query
        self.ok = False
        self.text = String()

    def run(mut self):
        self.text = find_nam_captures(self.seam, self.te, self.query, self.ok)

    def message(self) -> String:
        """The message to show when done."""
        return self.text if self.ok else "✗ " + self.text


def search_start_message(q: String) -> String:
    return "searching for NAM captures: " + q + "…"

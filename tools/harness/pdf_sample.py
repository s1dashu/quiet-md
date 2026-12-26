"""The PDF `pdf_pages.py` and `pdf_folder.py` read: each page a colour of its own, to tell which one shows."""
import colorsys

N = 12
rgb = [colorsys.hls_to_rgb(n / N, 0.8, 0.9) for n in range(N)]


def pdf(pages):
    """A PDF whose page n is filled with rgb[n], its number large in Helvetica (not embedded)."""
    objs = ["<</Type/Catalog/Pages 2 0 R>>",
            f"<</Type/Pages/Count {pages}/Kids[{' '.join(f'{4 + 2 * i} 0 R' for i in range(pages))}]>>",
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"]
    for i in range(pages):
        r, g, b = rgb[i]
        body = f"{r:.3f} {g:.3f} {b:.3f} rg 0 0 595 842 re f 0 g BT /F 64 Tf 60 720 Td (Page {i + 1}) Tj ET"
        objs += [f"<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Resources<</Font<</F 3 0 R>>>>/Contents {5 + 2 * i} 0 R>>",
                 f"<</Length {len(body)}>>stream\n{body}\nendstream"]
    out, at = b"%PDF-1.4\n", []
    for i, o in enumerate(objs):
        at.append(len(out))
        out += f"{i + 1} 0 obj{o}endobj\n".encode()
    xref = len(out)
    out += f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode() + b"".join(f"{a:010} 00000 n \n".encode() for a in at)
    return out + f"trailer<</Size {len(objs) + 1}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n".encode()


def page_of(c):
    """The page whose colour the pixel `c` is, from 1; None: none of them."""
    off = lambda n: sum(abs(a - 255 * b) for a, b in zip(c, rgb[n]))
    near = min(range(N), key=off)
    return near + 1 if off(near) < 24 else None

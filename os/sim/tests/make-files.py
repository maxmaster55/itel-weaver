#!/usr/bin/env python3
"""Generate small, original file-viewer fixtures; no downloaded content.

Run from the repo root in the pinned kernel shell. Outputs are gitignored.
"""
import io
import pathlib
import subprocess
import tarfile
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[2] / "target" / "file-fixtures"
ROOT.mkdir(parents=True, exist_ok=True)


def encode(name, *args):
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-y", "-threads", "1",
                    "-filter_threads", "1", *map(str, args), str(ROOT / name)], check=True)


(ROOT / "01-note.txt").write_text("WeaverOS file viewer\n\nPlain text with paragraphs.\n", encoding="utf-8")
(ROOT / "02-data.json").write_text('{"system": "WeaverOS", "ready": true}\n', encoding="utf-8")
(ROOT / "03-page.html").write_text("<html><h1>WeaverOS</h1><p>HTML &amp; text documents.</p><script>hidden()</script></html>", encoding="utf-8")
(ROOT / "04-utf16.txt").write_text("UTF-16 works too.\nSecond line.\n", encoding="utf-16")
(ROOT / "05-contact.vcf").write_text("BEGIN:VCARD\nVERSION:3.0\nFN:Viewer Test\nTEL:+123456789\nEND:VCARD\n", encoding="utf-8")
(ROOT / "06-event.ics").write_text("BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:Build WeaverOS\nDTSTART:20261107T090000\nLOCATION:Workbench\nEND:VEVENT\nEND:VCALENDAR\n", encoding="utf-8")
encode("07-image.png", "-f", "lavfi", "-i", "testsrc2=size=320x240", "-frames:v", "1")
for name in ["08-photo.jpg", "09-animation.gif", "10-bitmap.bmp", "11-icon.webp"]:
    encode(name, "-i", ROOT / "07-image.png", "-frames:v", "1")
for name in ["12-sound.wav", "13-song.mp3", "14-song.flac", "15-song.ogg", "16-song.m4a"]:
    encode(name, "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=22050:duration=8")
for name, codec in [("17-movie.mp4", "mpeg4"), ("18-movie.avi", "mjpeg"), ("19-movie.3gp", "h263")]:
    encode(name, "-f", "lavfi", "-i", "testsrc2=size=176x144:rate=10:duration=8",
           "-f", "lavfi", "-i", "sine=frequency=660:sample_rate=22050:duration=8",
           "-c:v", codec, "-c:a", "aac", "-shortest")

# Minimal standards-compliant one-page PDF with real extractable text.
pdf = bytearray(b"%PDF-1.4\n")
stream = b"BT /F1 18 Tf 40 200 Td (WeaverOS PDF text preview) Tj ET"
objects = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
           b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
           b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
           b"<< /Length " + str(len(stream)).encode() + b" >>\nstream\n" + stream + b"\nendstream"]
offsets = [0]
for i, obj in enumerate(objects, 1):
    offsets.append(len(pdf))
    pdf.extend(f"{i} 0 obj\n".encode() + obj + b"\nendobj\n")
xref = len(pdf)
pdf.extend(f"xref\n0 {len(offsets)}\n0000000000 65535 f \n".encode())
for offset in offsets[1:]:
    pdf.extend(f"{offset:010} 00000 n \n".encode())
pdf.extend(f"trailer\n<< /Size {len(offsets)} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode())
(ROOT / "20-document.pdf").write_bytes(pdf)
for name, member, content in [
    ("21-document.docx", "word/document.xml", '<w:document xmlns:w="urn:test"><w:body><w:p><w:r><w:t>Word document preview</w:t></w:r></w:p></w:body></w:document>'),
    ("22-book.epub", "OEBPS/chapter.xhtml", "<html><body><h1>Chapter one</h1><p>An original WeaverOS book.</p></body></html>"),
    ("23-archive.zip", "hello.txt", "Hello from the archive.\n"),
]:
    with zipfile.ZipFile(ROOT / name, "w", compression=zipfile.ZIP_DEFLATED) as z:
        z.writestr(member, content)
with tarfile.open(ROOT / "24-archive.tar", "w", format=tarfile.USTAR_FORMAT) as t:
    b = b"A bounded TAR listing.\n"
    info = tarfile.TarInfo("hello.txt")
    info.size = len(b)
    t.addfile(info, io.BytesIO(b))
(ROOT / "25-broken.png").write_bytes(b"\x89PNG\r\n\x1a\nnot an image")
(ROOT / "26-unknown.bin").write_bytes(bytes(range(256)))
print(ROOT)

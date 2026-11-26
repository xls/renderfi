"""Write the JPEG fixtures for ../jpeg.rs (arithmetic coding, 12-bit
samples, ICC profiles) with cjpeg and jpegtran (libjpeg-turbo 3.x).

    python3 gen_jpeg.py

- tex.jpg: a 32 x 24 texture, 4:2:0, Huffman (the reference);
- tarith.jpg: the same coefficients, arithmetic coded, restart every 3 MCUs;
- tarithp.jpg: the same coefficients, progressive and arithmetic coded;
- t12.jpg: 12-bit, 4:2:0, from the texture formula at 12 bits;
- t12ap.jpg: t12.jpg progressive and arithmetic coded;
- ticc.jpg: tex.jpg with a small RGB matrix/TRC ICC profile split into
  three APP2 chunks, stored out of order.
The pixel formula is repeated in ../jpeg.rs.
"""
import os
import struct
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
W, H = 32, 24


def texture(x, y, maxval):
    """r, g, b in 0..maxval: gradients plus some fine detail."""
    r = x * 6 + (x * y * 7) % 37
    g = y * 9 + ((x + 3) * (y + 5) * 13) % 41
    b = ((x * x + 3 * y * y) * 5) % 256
    return [v * maxval // 255 for v in (min(r, 255), min(g, 255), b)]


def ppm(path, maxval):
    with open(path, 'wb') as f:
        f.write(b'P6\n%d %d\n%d\n' % (W, H, maxval))
        for y in range(H):
            for x in range(W):
                for v in texture(x, y, maxval):
                    f.write(bytes([v]) if maxval < 256 else struct.pack('>H', v))


def run(*cmd):
    subprocess.run(list(cmd), check=True)


def icc_profile():
    """A Display P3 style matrix/TRC profile (D50 PCS, gamma 2.2)."""
    def xyz(x, y, z):
        return b'XYZ \0\0\0\0' + b''.join(struct.pack('>i', round(v * 65536)) for v in (x, y, z))
    curve = b'curv\0\0\0\0' + struct.pack('>IH', 1, round(2.2 * 256)) + b'\0\0'
    desc = b'desc\0\0\0\0' + struct.pack('>I', 5) + b'test\0' + b'\0' * 79
    tags = [(b'desc', desc), (b'wtpt', xyz(0.9642, 1.0, 0.8249)),
            (b'rXYZ', xyz(0.5151, 0.2412, -0.0011)), (b'gXYZ', xyz(0.2920, 0.6922, 0.0419)),
            (b'bXYZ', xyz(0.1571, 0.0666, 0.7841)),
            (b'rTRC', curve), (b'gTRC', curve), (b'bTRC', curve)]
    offset = 128 + 4 + 12 * len(tags)
    table, data = b'', b''
    for sig, body in tags:
        table += sig + struct.pack('>II', offset + len(data), len(body))
        data += body + b'\0' * (-len(body) % 4)
    size = offset + len(data)
    header = struct.pack('>I', size) + b'none' + bytes([4, 0x20, 0, 0]) + b'mntrRGB XYZ '
    header += struct.pack('>6H', 2024, 1, 1, 0, 0, 0) + b'acsp' + b'\0' * 24
    header += struct.pack('>iii', 63190, 65536, 54061)  # D50
    header += b'\0' * (128 - len(header))
    return header + struct.pack('>I', len(tags)) + table + data


def with_icc(jpeg, profile, order):
    """Insert the profile after SOI as len(order) APP2 chunks, in `order`."""
    n = len(order)
    size = -(-len(profile) // n)
    chunks = [profile[i * size:(i + 1) * size] for i in range(n)]
    segs = b''
    for i in order:
        body = b'ICC_PROFILE\0' + bytes([i + 1, n]) + chunks[i]
        segs += b'\xff\xe2' + struct.pack('>H', len(body) + 2) + body
    return jpeg[:2] + segs + jpeg[2:]


def main():
    p8 = os.path.join(HERE, 'tex.ppm')
    p12 = os.path.join(HERE, 'tex12.ppm')
    ppm(p8, 255)
    ppm(p12, 4095)
    out = lambda n: os.path.join(HERE, n)
    run('cjpeg', '-quality', '90', '-sample', '2x2', '-outfile', out('tex.jpg'), p8)
    run('jpegtran', '-arithmetic', '-restart', '3B', '-outfile', out('tarith.jpg'), out('tex.jpg'))
    run('jpegtran', '-arithmetic', '-progressive', '-outfile', out('tarithp.jpg'), out('tex.jpg'))
    run('cjpeg', '-precision', '12', '-quality', '90', '-sample', '2x2', '-outfile', out('t12.jpg'), p12)
    run('jpegtran', '-arithmetic', '-progressive', '-outfile', out('t12ap.jpg'), out('t12.jpg'))
    with open(out('tex.jpg'), 'rb') as f:
        jpeg = f.read()
    with open(out('ticc.jpg'), 'wb') as f:
        f.write(with_icc(jpeg, icc_profile(), [2, 0, 1]))
    os.remove(p8)
    os.remove(p12)


main()

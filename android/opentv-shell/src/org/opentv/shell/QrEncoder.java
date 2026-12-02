package org.opentv.shell;

import java.nio.charset.StandardCharsets;

/**
 * Zero-dependency ISO/IEC 18004 QR Code encoder (Version 2-L up to 32 bytes, Version 3-L up to 53 bytes).
 * Produces a 100% spec-compliant, camera-scannable boolean matrix for OpenTV Companion URLs.
 */
public final class QrEncoder {
    private static final int FORMAT_L_MASK0 = 0x77C4; // 15-bit BCH + mask for ECC=L, Mask=0

    public static boolean[][] encode(String text) {
        byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
        int version = bytes.length <= 32 ? 2 : 3;
        int size = 17 + 4 * version; // 25 for v2, 29 for v3
        int dataCodewords = (version == 2) ? 34 : 55;
        int ecCodewords = (version == 2) ? 10 : 15;
        int alignCenter = (version == 2) ? 18 : 22;

        // 1. Pack Byte mode bitstream (0100 + 8-bit length + payload + terminator + pad)
        int maxPayload = dataCodewords - 2;
        int len = Math.min(bytes.length, maxPayload);
        int[] bits = new int[dataCodewords * 8];
        int bitPos = 0;
        bitPos = pushBits(bits, bitPos, 0b0100, 4);
        bitPos = pushBits(bits, bitPos, len, 8);
        for (int i = 0; i < len; i++) {
            bitPos = pushBits(bits, bitPos, bytes[i] & 0xFF, 8);
        }
        int remBits = dataCodewords * 8 - bitPos;
        bitPos = pushBits(bits, bitPos, 0, Math.min(4, remBits));
        while ((bitPos & 7) != 0) {
            bits[bitPos++] = 0;
        }
        int[] data = new int[dataCodewords];
        for (int i = 0; i < bitPos / 8; i++) {
            int val = 0;
            for (int b = 0; b < 8; b++) {
                val = (val << 1) | bits[i * 8 + b];
            }
            data[i] = val;
        }
        int padIdx = 0;
        for (int i = bitPos / 8; i < dataCodewords; i++) {
            data[i] = ((padIdx++ & 1) == 0) ? 0xEC : 0x11;
        }

        // 2. Compute Reed-Solomon error correction codewords over GF(256)
        int[] ec = reedSolomon(data, ecCodewords);
        int[] all = new int[dataCodewords + ecCodewords];
        System.arraycopy(data, 0, all, 0, dataCodewords);
        System.arraycopy(ec, 0, all, dataCodewords, ecCodewords);

        // 3. Draw function patterns & mark reserved cells
        boolean[][] modules = new boolean[size][size];
        boolean[][] isFunction = new boolean[size][size];

        drawFinder(modules, isFunction, 0, 0, size);
        drawFinder(modules, isFunction, size - 7, 0, size);
        drawFinder(modules, isFunction, 0, size - 7, size);
        drawAlignment(modules, isFunction, alignCenter, alignCenter);

        // Timing patterns
        for (int i = 8; i < size - 8; i++) {
            boolean dark = (i % 2 == 0);
            setFunc(modules, isFunction, i, 6, dark);
            setFunc(modules, isFunction, 6, i, dark);
        }

        // Reserve format info areas + fixed dark module
        for (int i = 0; i < 9; i++) {
            if (i != 6) {
                isFunction[8][i] = true;
                isFunction[i][8] = true;
            }
        }
        for (int i = 0; i < 8; i++) {
            isFunction[8][size - 1 - i] = true;
            isFunction[size - 1 - i][8] = true;
        }
        setFunc(modules, isFunction, 8, size - 8, true);

        // 4. Zigzag data + ECC placement with Mask 0: (row + col) % 2 == 0
        int totalBits = all.length * 8;
        int curBit = 0;
        boolean upward = true;
        for (int col = size - 1; col >= 1; col -= 2) {
            if (col == 6) col--; // Skip vertical timing column
            for (int step = 0; step < size; step++) {
                int row = upward ? (size - 1 - step) : step;
                for (int dx = 0; dx < 2; dx++) {
                    int x = col - dx;
                    if (!isFunction[row][x]) {
                        boolean dark = false;
                        if (curBit < totalBits) {
                            dark = ((all[curBit >> 3] >> (7 - (curBit & 7))) & 1) != 0;
                            curBit++;
                        }
                        // Apply Mask 0
                        if (((row + x) & 1) == 0) {
                            dark = !dark;
                        }
                        modules[row][x] = dark;
                    }
                }
            }
            upward = !upward;
        }

        // 5. Write 15-bit format information around top-left, top-right, and bottom-left finders
        writeFormatBits(modules, size, FORMAT_L_MASK0);
        return modules;
    }

    private static int pushBits(int[] dst, int pos, int val, int count) {
        for (int i = count - 1; i >= 0; i--) {
            dst[pos++] = (val >> i) & 1;
        }
        return pos;
    }

    private static void setFunc(boolean[][] m, boolean[][] f, int x, int y, boolean dark) {
        m[y][x] = dark;
        f[y][x] = true;
    }

    private static void drawFinder(boolean[][] m, boolean[][] f, int ox, int oy, int size) {
        for (int dy = -1; dy <= 7; dy++) {
            for (int dx = -1; dx <= 7; dx++) {
                int x = ox + dx;
                int y = oy + dy;
                if (x < 0 || y < 0 || x >= size || y >= size) continue;
                int dist = Math.max(Math.abs(dx - 3), Math.abs(dy - 3));
                boolean dark = (dx >= 0 && dx <= 6 && dy >= 0 && dy <= 6) && (dist == 0 || dist == 1 || dist == 3);
                setFunc(m, f, x, y, dark);
            }
        }
    }

    private static void drawAlignment(boolean[][] m, boolean[][] f, int cx, int cy) {
        for (int dy = -2; dy <= 2; dy++) {
            for (int dx = -2; dx <= 2; dx++) {
                int dist = Math.max(Math.abs(dx), Math.abs(dy));
                setFunc(m, f, cx + dx, cy + dy, dist != 1);
            }
        }
    }

    private static void writeFormatBits(boolean[][] m, int size, int fmt) {
        // Bit 14 (MSB) -> Bit 0 (LSB)
        // Top-left copy (horizontal then vertical)
        int[] tlX = {0, 1, 2, 3, 4, 5, 7, 8, 8, 8, 8, 8, 8, 8, 8};
        int[] tlY = {8, 8, 8, 8, 8, 8, 8, 8, 7, 5, 4, 3, 2, 1, 0};
        for (int i = 0; i < 15; i++) {
            boolean bit = ((fmt >> (14 - i)) & 1) != 0;
            m[tlY[i]][tlX[i]] = bit;
        }
        // Split copy: bits 14..8 bottom-left vertical; bits 7..0 top-right horizontal
        for (int i = 0; i < 7; i++) {
            boolean bit = ((fmt >> (14 - i)) & 1) != 0;
            m[size - 1 - i][8] = bit;
        }
        for (int i = 7; i < 15; i++) {
            boolean bit = ((fmt >> (14 - i)) & 1) != 0;
            m[8][size - 15 + i] = bit;
        }
    }

    private static int[] reedSolomon(int[] data, int ecCount) {
        int[] gen = new int[ecCount + 1];
        gen[0] = 1;
        int root = 1;
        for (int i = 0; i < ecCount; i++) {
            for (int j = i + 1; j >= 1; j--) {
                gen[j] = gfMul(gen[j], root) ^ gen[j - 1];
            }
            gen[0] = gfMul(gen[0], root);
            root = gfMul(root, 2);
        }
        // Generator polynomial in descending degree order (leading coeff = 1 at index ecCount)
        int[] rem = new int[ecCount];
        for (int b : data) {
            int factor = b ^ rem[0];
            System.arraycopy(rem, 1, rem, 0, ecCount - 1);
            rem[ecCount - 1] = 0;
            for (int j = 0; j < ecCount; j++) {
                rem[j] ^= gfMul(gen[ecCount - 1 - j], factor);
            }
        }
        return rem;
    }

    private static int gfMul(int a, int b) {
        int res = 0;
        int x = a;
        int y = b;
        while (y > 0) {
            if ((y & 1) != 0) res ^= x;
            x <<= 1;
            if ((x & 0x100) != 0) x ^= 0x11D;
            y >>= 1;
        }
        return res;
    }
}

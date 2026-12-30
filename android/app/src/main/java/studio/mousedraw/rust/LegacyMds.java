package studio.mousedraw.rust;

import com.google.gson.Strictness;
import com.google.gson.stream.JsonReader;
import com.google.gson.stream.JsonToken;

import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.Channels;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;
import java.util.regex.Pattern;
import java.util.zip.CRC32;

/** Inspect a revision without instantiating a document or decoding images.
 * Reassembly uses exactly the bytes read here, including unknown metadata. */
final class LegacyMds {
    enum Kind { JOURNAL, DOCUMENT, RESCUE }
    static final int MAX_BLOCK = 262145;
    static final int MAX_HEADER = 16 << 20;
    static final long DOCUMENT_LIMIT = 1792L << 20;
    static final Pattern HASH = Pattern.compile("[0-9a-f]{64}");
    private static final long RESCUE_LIMIT = 650L << 20;
    private static final int FIXED = 48, ENTRY = 36;
    private static final byte[] SIGNATURE = {'M','D','S',26,'0','0','0','1'};
    private static final String HEX = "0123456789abcdef";

    final byte[] header;
    final int width, height, count;
    final long bytes;
    final String signature;
    final Rescue rescue;
    long revision;
    private final int table;
    private final ByteBuffer fields;
    private final Integer[] byDigest;

    static MessageDigest digest() {
        try { return MessageDigest.getInstance("SHA-256"); }
        catch (NoSuchAlgorithmException impossible) { throw new AssertionError(impossible); }
    }

    static String hex(byte[] bytes, int start) {
        char[] result = new char[64];
        for (int i = 0; i < 32; i++) {
            int value = bytes[start + i] & 255;
            result[2 * i] = HEX.charAt(value >>> 4);
            result[2 * i + 1] = HEX.charAt(value & 15);
        }
        return new String(result);
    }

    static String sha(byte[] bytes) { return hex(digest().digest(bytes), 0); }

    static void check(boolean valid) throws IOException {
        if (!valid) throw new IOException("旧版工程格式或校验无效");
    }

    static JsonReader json(byte[] data, int at, int length) {
        JsonReader reader = new JsonReader(new InputStreamReader(
                new ByteArrayInputStream(data, at, length), StandardCharsets.UTF_8.newDecoder()));
        reader.setStrictness(Strictness.STRICT);
        reader.setNestingLimit(80);
        return reader;
    }

    // This envelope uses Java modified UTF-8 and big-endian integers, unlike
    // the little-endian MDS header that follows. A stored path is never opened.
    static final class Rescue {
        final String label, revision;
        final long size, time;
        final int length;

        Rescue(DataInputStream in, String directory) throws IOException {
            String original = in.readUTF();
            revision = in.readUTF();
            size = in.readLong();
            time = in.readLong();
            length = in.readInt();
            check(original.length() <= 3000 && original.length() > 4
                    && original.regionMatches(true, original.length() - 4, ".mds", 0, 4)
                    && StandardCharsets.UTF_8.newEncoder().canEncode(original)
                    && directory.equals(sha(original.getBytes(StandardCharsets.UTF_8)))
                    && HASH.matcher(revision).matches() && size <= RESCUE_LIMIT && size >= length
                    && length >= FIXED + 2 && length <= MAX_HEADER && time > 0);
            int base = Math.max(original.lastIndexOf('/'), original.lastIndexOf('\\')) + 1;
            label = original.substring(base, original.length() - 4);
        }
    }

    static LegacyMds read(FileChannel file, Kind kind, String directory) throws IOException {
        DataInputStream in = new DataInputStream(Channels.newInputStream(file));
        Rescue rescue = kind == Kind.RESCUE ? new Rescue(in, directory) : null;
        byte[] prefix = new byte[FIXED];
        in.readFully(prefix);
        for (int i = 0; i < SIGNATURE.length; i++) check(prefix[i] == SIGNATURE[i]);
        int length = ByteBuffer.wrap(prefix).order(ByteOrder.LITTLE_ENDIAN).getInt(8);
        check(length >= FIXED + 2 && length <= MAX_HEADER);
        if (rescue != null) check(rescue.length == length);
        long remaining = file.size() - file.position();
        check(remaining >= length - FIXED
                && (kind == Kind.DOCUMENT || remaining == length - FIXED));
        byte[] header = new byte[length];
        System.arraycopy(prefix, 0, header, 0, FIXED);
        in.readFully(header, FIXED, length - FIXED);
        LegacyMds parsed = new LegacyMds(header, rescue);
        if (kind == Kind.DOCUMENT) check(file.size() == parsed.bytes);
        if (rescue != null) check(rescue.size == parsed.bytes);
        return parsed;
    }

    int size(int i) { return fields.getInt(table + ENTRY * i); }
    int digestOffset(int i) { return table + ENTRY * i + 4; }
    String hash(int i) { return hex(header, digestOffset(i)); }

    // Compare the stored bytes in place. An order vector replaces up to
    // 65,536 hex strings, hash buckets and a second large lookup map.
    private int compare(int i, byte[] digest, int at) {
        int start = digestOffset(i);
        for (int b = 0; b < 32; b++) {
            int delta = (header[start + b] & 255) - (digest[at + b] & 255);
            if (delta != 0) return delta;
        }
        return 0;
    }

    boolean matches(int index, byte[] digest) {
        return digest.length == 32 && compare(index, digest, 0) == 0;
    }

    int lookup(byte[] digest, int at) {
        if (at < 0 || at > digest.length - 32) return -1;
        int left = 0, right = count;
        while (left < right) {
            int mid = (left + right) >>> 1;
            int i = byDigest[mid];
            int delta = compare(i, digest, at);
            if (delta == 0) return i;
            if (delta < 0) left = mid + 1;
            else right = mid;
        }
        return -1;
    }

    private int word(int at) { return fields.getShort(at) & 65535; }

    private LegacyMds(byte[] raw, Rescue checkpoint) throws IOException {
        header = raw;
        rescue = checkpoint;
        fields = ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN);
        CRC32 crc = new CRC32();
        crc.update(raw, 16, raw.length - 16);
        check((int) crc.getValue() == fields.getInt(12));
        int metadata = fields.getInt(16), cover = fields.getInt(20), planes = fields.getInt(28);
        count = fields.getInt(24);
        width = word(36);
        height = word(38);
        int flags = word(34), layers = word(44);
        float dpi = fields.getFloat(40);
        int scale = (flags & 2) == 0 ? 1 : 2;
        check(width > 0 && width <= 16384 && height > 0 && height <= 16384
                && (long) width * height <= 67108864 && Float.isFinite(dpi) && dpi > 0
                && word(32) == 256 && word(46) == 0 && flags <= 3 && layers > 0
                && planes >= layers * scale && planes <= 1024 * scale && planes % scale == 0
                && metadata >= 2 && metadata <= MAX_HEADER && cover >= 0 && cover <= 1 << 20
                && count > 0 && count <= 65536);
        int references = ((width + 255) >> 8) * ((height + 255) >> 8) * planes;
        table = raw.length - count * ENTRY;
        check(references <= 65536 && table == FIXED + metadata + cover + 4 * references);
        boolean[] seen = new boolean[count];
        for (int at = FIXED + metadata + cover; at < table; at += 4) {
            int index = fields.getInt(at);
            check(index >= 0 && index < count);
            seen[index] = true;
        }
        long total = raw.length;
        byDigest = new Integer[count];
        for (int i = 0; i < count; i++) {
            int n = size(i);
            check(n >= 2 && n <= MAX_BLOCK);
            byDigest[i] = i;
            total += n;
        }
        check(total <= DOCUMENT_LIMIT);
        Arrays.sort(byDigest, (a, b) -> compare(a, raw, digestOffset(b)));
        for (int i = 1; i < count; i++) {
            check(compare(byDigest[i - 1], raw, digestOffset(byDigest[i])) != 0);
        }
        bytes = total;
        try (JsonReader in = json(raw, FIXED + cover, metadata)) {
            int w = 0, h = 0, depth = 8, n = 0;
            boolean assets = false;
            double resolution = 0;
            Set<String> keys = new HashSet<>();
            in.beginObject();
            while (in.hasNext()) {
                String key = in.nextName();
                check(keys.size() < 4096 && keys.add(key));
                switch (key) {
                    case "width" -> w = in.nextInt();
                    case "height" -> h = in.nextInt();
                    case "dpi" -> resolution = in.nextDouble();
                    case "depth" -> depth = in.nextInt();
                    case "nativeRevision" -> {
                        revision = in.nextLong();
                        check(revision >= 0 && revision <= 9007199254740991L);
                    }
                    case "layers" -> {
                        in.beginArray();
                        while (in.hasNext()) {
                            check(++n <= layers && in.peek() == JsonToken.BEGIN_OBJECT);
                            in.skipValue();
                        }
                        in.endArray();
                    }
                    case "assets" -> {
                        if (in.peek() == JsonToken.NULL) in.nextNull();
                        else {
                            assets = true;
                            verifyAssets(in, seen, references);
                        }
                    }
                    default -> in.skipValue();
                }
            }
            in.endObject();
            check(in.peek() == JsonToken.END_DOCUMENT && w == width && h == height
                    && n == layers && (float) resolution == dpi && depth == 8 * scale
                    && assets == ((flags & 1) != 0));
        } catch (IllegalStateException | NumberFormatException invalid) {
            throw new IOException("旧版工程描述无效");
        }
        for (boolean used : seen) check(used);
        signature = sha(raw);
    }

    private void verifyAssets(JsonReader in, boolean[] seen, int references) throws IOException {
        long total = 0;
        int entries = 0;
        in.beginArray();
        while (in.hasNext()) {
            check(++entries <= 2048);
            long expected = -1, length = 0;
            boolean parts = false;
            in.beginObject();
            while (in.hasNext()) {
                switch (in.nextName()) {
                    case "size" -> {
                        check(expected == -1);
                        expected = in.nextLong();
                        check(expected >= 2);
                    }
                    case "parts" -> {
                        check(!parts);
                        parts = true;
                        in.beginArray();
                        while (in.hasNext()) {
                            int i = in.nextInt();
                            check(++references <= 65536 && i >= 0 && i < count);
                            seen[i] = true;
                            length += size(i);
                        }
                        in.endArray();
                    }
                    default -> in.skipValue();
                }
            }
            in.endObject();
            check(length > 0 && length == expected);
            total += length;
            check(total <= 512L << 20);
        }
        in.endArray();
        check(entries > 0);
    }
}

package sa.ingenious.pdf.internal;

import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Map;

/**
 * Minimal, zero-dependency UTF-8 JSON serializer for cold FFI configuration objects. Not part of
 * the public API.
 */
public final class JsonWriter {
  private final StringBuilder out = new StringBuilder(128);
  private boolean needComma;

  public JsonWriter beginObject() {
    comma();
    out.append('{');
    needComma = false;
    return this;
  }

  public JsonWriter endObject() {
    out.append('}');
    needComma = true;
    return this;
  }

  public JsonWriter beginArray() {
    comma();
    out.append('[');
    needComma = false;
    return this;
  }

  public JsonWriter endArray() {
    out.append(']');
    needComma = true;
    return this;
  }

  public JsonWriter key(String name) {
    comma();
    quote(name);
    out.append(':');
    needComma = false;
    return this;
  }

  public JsonWriter field(String name, String value) {
    return key(name).string(value);
  }

  public JsonWriter field(String name, boolean value) {
    key(name);
    out.append(value);
    needComma = true;
    return this;
  }

  public JsonWriter field(String name, long value) {
    key(name);
    out.append(value);
    needComma = true;
    return this;
  }

  public JsonWriter field(String name, double value) {
    if (!Double.isFinite(value)) {
      throw new IllegalArgumentException(name + " must be finite: " + value);
    }
    key(name);
    out.append(value);
    needComma = true;
    return this;
  }

  public JsonWriter fieldStrings(String name, List<String> values) {
    key(name).beginArray();
    for (String value : values) {
      string(value);
    }
    return endArray();
  }

  public JsonWriter fieldStringMap(String name, Map<String, String> values) {
    key(name).beginObject();
    for (var entry : values.entrySet()) {
      field(entry.getKey(), entry.getValue());
    }
    return endObject();
  }

  public JsonWriter string(String value) {
    comma();
    quote(value);
    needComma = true;
    return this;
  }

  public JsonWriter number(double value) {
    if (!Double.isFinite(value)) {
      throw new IllegalArgumentException("JSON number must be finite: " + value);
    }
    comma();
    out.append(value);
    needComma = true;
    return this;
  }

  public byte[] toUtf8Bytes() {
    return out.toString().getBytes(StandardCharsets.UTF_8);
  }

  private void comma() {
    if (needComma) {
      out.append(',');
    }
  }

  private static final char[] HEX = "0123456789abcdef".toCharArray();

  private void quote(String s) {
    out.append('"');
    int len = s.length();
    for (int i = 0; i < len; i++) {
      char c = s.charAt(i);
      switch (c) {
        case '"' -> out.append("\\\"");
        case '\\' -> out.append("\\\\");
        case '\b' -> out.append("\\b");
        case '\f' -> out.append("\\f");
        case '\n' -> out.append("\\n");
        case '\r' -> out.append("\\r");
        case '\t' -> out.append("\\t");
        default -> {
          if (c < 0x20) {
            out.append("\\u00");
            out.append(HEX[(c >>> 4) & 0xF]);
            out.append(HEX[c & 0xF]);
          } else if (Character.isHighSurrogate(c)) {
            if (i + 1 >= len || !Character.isLowSurrogate(s.charAt(i + 1))) {
              throw new IllegalArgumentException("unpaired UTF-16 high surrogate in JSON string");
            }
            out.append(c);
            out.append(s.charAt(++i));
          } else if (Character.isLowSurrogate(c)) {
            throw new IllegalArgumentException("unpaired UTF-16 low surrogate in JSON string");
          } else {
            out.append(c);
          }
        }
      }
    }
    out.append('"');
  }
}

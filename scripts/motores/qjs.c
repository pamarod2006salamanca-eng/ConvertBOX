// Ejecuta un guion con el motor de JavaScript de macOS, para no llevar otro.
//
// yt-dlp necesita uno para YouTube y sabe usar QuickJS. Este programa responde a
// las dos órdenes que le da: `qjs --help`, para ver la versión, y `qjs --script archivo`.
// El guion solo puede calcular y escribir texto: no ve archivos ni la red.
#include <JavaScriptCore/JavaScriptCore.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void write_value(JSContextRef js, JSValueRef value, FILE *out) {
    JSStringRef text = JSValueToStringCopy(js, value, NULL);
    if (!text) return;
    size_t size = JSStringGetMaximumUTF8CStringSize(text);
    char *buffer = malloc(size);
    if (buffer) {
        size_t used = JSStringGetUTF8CString(text, buffer, size);
        if (used) fwrite(buffer, 1, used - 1, out);
        free(buffer);
    }
    JSStringRelease(text);
}

static JSValueRef print(JSContextRef js, JSObjectRef f, JSObjectRef self, size_t n, const JSValueRef args[], JSValueRef *error) {
    for (size_t i = 0; i < n; i++) {
        if (i) fputc(' ', stdout);
        write_value(js, args[i], stdout);
    }
    fputc('\n', stdout);
    return JSValueMakeUndefined(js);
}

static void set(JSContextRef js, JSObjectRef object, const char *name, JSValueRef value) {
    JSStringRef key = JSStringCreateWithUTF8CString(name);
    JSObjectSetProperty(js, object, key, value, kJSPropertyAttributeNone, NULL);
    JSStringRelease(key);
}

static char *read_file(const char *path) {
    FILE *file = fopen(path, "rb");
    if (!file) return NULL;
    char *text = NULL;
    if (fseek(file, 0, SEEK_END) == 0) {
        long size = ftell(file);
        rewind(file);
        if (size >= 0 && (text = malloc(size + 1))) text[fread(text, 1, size, file)] = 0;
    }
    fclose(file);
    return text;
}

int main(int count, char **args) {
    if (count != 3 || strcmp(args[1], "--script")) {
        puts("QuickJS version 2025-09-13 (compatible: JavaScriptCore de macOS)");
        return count == 2 && !strcmp(args[1], "--help") ? 0 : 1;
    }
    char *text = read_file(args[2]);
    if (!text) {
        perror(args[2]);
        return 1;
    }
    JSGlobalContextRef js = JSGlobalContextCreate(NULL);
    JSObjectRef console = JSObjectMake(js, NULL, NULL);
    JSStringRef name = JSStringCreateWithUTF8CString("log");
    JSValueRef log = JSObjectMakeFunctionWithCallback(js, name, print);
    set(js, console, "log", log);
    set(js, JSContextGetGlobalObject(js), "console", console);
    set(js, JSContextGetGlobalObject(js), "print", log);

    JSStringRef script = JSStringCreateWithUTF8CString(text);
    JSValueRef error = NULL;
    JSEvaluateScript(js, script, NULL, NULL, 1, &error);
    if (error) {
        write_value(js, error, stderr);
        fputc('\n', stderr);
        return 1;
    }
    return fflush(stdout) ? 1 : 0;
}

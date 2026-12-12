/*
 * basalt-hud — Basalt 的 prefill / decode 吞吐悬浮小组件（C + GTK3）
 *
 * 只做一件事：每秒读一次 Basalt 的 http://127.0.0.1:8080/metrics（JSON 快照），
 * 在桌面右上角画一张小卡片，显示当前 prefill（PP）和 decode（TG）速率。
 * 取数规则与 Basalt 控制台 Speed 面板一致：
 *   PP  正在读提示词时取 live.prefill_tok_s_mean；否则取最近一次真正读了
 *       >= 512 个新 token 的请求的读取速率。
 *   TG  正在生成时取 live.tok_s；否则取最近一次已完成请求的 decode_tok_s。
 *
 * 依赖：GTK3、cairo、pango（系统里都是运行时自带的）。
 * 许可：MIT。
 */
#define _GNU_SOURCE
#include <gtk/gtk.h>
#include <cairo.h>
#include <pango/pangocairo.h>

#include <arpa/inet.h>
#include <netdb.h>
#include <netinet/in.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <fcntl.h>
#include <sys/file.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#define HUD_VERSION "1.0.1"
#define CARD_W 258
#define CARD_H 133
#define CARD_RADIUS 14
#define MIN_READ 512

/* ------------------------------------------------------------------ 状态 */

enum { ST_OFFLINE = 0, ST_IDLE, ST_READING, ST_GENERATING, ST_LOADING };

typedef struct {
    int state;
    double pp, tg;
    int pp_live, tg_live;
    char model[40];
    char gpu[64];
    int queue;
    char phase[96];
    char error[96];
} summary_t;

static summary_t g_sum;
static GtkWidget *g_win;
static int g_pinned = 1;
static int g_ready = 0;
static int g_pos_x = -1, g_pos_y = -1;
static guint g_save_timer = 0;
static volatile int g_stop = 0;
static int g_interval_ms = 1000;
static char g_state_path[512];
static int g_lock_fd = -1;

/* ------------------------------------------------------------------ JSON */

enum { JT_UNDEF = 0, JT_OBJ, JT_ARR, JT_STR, JT_PRIM };

typedef struct {
    int type, start, end, size, parent;
} jtok;

/* 一个够用的 JSON 词法分析：把输入切成带父子关系的 token 表。 */
static int js_parse(const char *s, size_t len, jtok *t, int max)
{
    int n = 0, i = 0, container = -1, sp = 0;
    int stack[128];

    while (i < (int)len && n < max) {
        char c = s[i];
        if (c == '{' || c == '[') {
            if (sp >= 128) return -1;
            t[n].type = (c == '{') ? JT_OBJ : JT_ARR;
            t[n].start = i;
            t[n].end = -1;
            t[n].size = 0;
            t[n].parent = container;
            if (container >= 0) t[container].size++;
            stack[sp++] = n;
            container = n;
            n++;
            i++;
        } else if (c == '}' || c == ']') {
            if (sp == 0) return -1;
            t[stack[--sp]].end = i + 1;
            container = (sp > 0) ? stack[sp - 1] : -1;
            i++;
        } else if (c == '"') {
            int start = ++i;
            while (i < (int)len) {
                if (s[i] == '\\') i += 2;
                else if (s[i] == '"') break;
                else i++;
            }
            t[n].type = JT_STR;
            t[n].start = start;
            t[n].end = i;
            t[n].size = 0;
            t[n].parent = container;
            if (container >= 0) t[container].size++;
            n++;
            i++;
        } else if (c == ',' || c == ':' || c == ' ' || c == '\t' || c == '\n' || c == '\r') {
            i++;
        } else {
            int start = i;
            while (i < (int)len && !strchr(",}] \t\r\n", s[i])) i++;
            t[n].type = JT_PRIM;
            t[n].start = start;
            t[n].end = i;
            t[n].size = 0;
            t[n].parent = container;
            if (container >= 0) t[container].size++;
            n++;
        }
    }
    return n;
}

/* 对象里 key 对应的值 token；没有返回 -1。 */
static int js_obj(const char *js, const jtok *t, int n, int obj, const char *key)
{
    if (obj < 0 || obj >= n) return -1;
    size_t klen = strlen(key);
    for (int i = obj + 1; i < n; i++) {
        if (t[i].parent != obj || t[i].type != JT_STR) continue;
        if ((size_t)(t[i].end - t[i].start) != klen) continue;
        if (memcmp(js + t[i].start, key, klen) != 0) continue;
        if (i + 1 < n) return i + 1;
        return -1;
    }
    return -1;
}

/* 数组的第 idx 个元素。 */
static int js_arr(const jtok *t, int n, int arr, int idx)
{
    if (arr < 0 || arr >= n) return -1;
    int seen = 0;
    for (int i = arr + 1; i < n; i++) {
        if (t[i].parent != arr) continue;
        if (seen++ == idx) return i;
    }
    return -1;
}

static double js_num(const char *js, const jtok *t, int idx, double def)
{
    if (idx < 0) return def;
    if (t[idx].type != JT_PRIM) return def;
    char buf[64];
    int len = t[idx].end - t[idx].start;
    if (len <= 0 || len >= (int)sizeof buf) return def;
    memcpy(buf, js + t[idx].start, len);
    buf[len] = 0;
    if (strcmp(buf, "null") == 0) return def;
    char *end = NULL;
    double v = strtod(buf, &end);
    return (end && end != buf) ? v : def;
}

static void js_str(const char *js, const jtok *t, int idx, char *out, size_t cap)
{
    if (cap == 0) return;
    out[0] = 0;
    if (idx < 0 || t[idx].type != JT_STR) return;
    size_t len = (size_t)(t[idx].end - t[idx].start);
    if (len >= cap) len = cap - 1;
    memcpy(out, js + t[idx].start, len);
    out[len] = 0;
}

/* ------------------------------------------------------------------ HTTP */

static char *http_get(const char *host, int port, const char *path, size_t *out_len)
{
    struct addrinfo hints, *res = NULL, *p;
    char portstr[16];
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    snprintf(portstr, sizeof portstr, "%d", port);

    if (getaddrinfo(host, portstr, &hints, &res) != 0) return NULL;

    int fd = -1;
    for (p = res; p; p = p->ai_next) {
        fd = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (fd < 0) continue;
        struct timeval tv = { 3, 0 };
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof tv);
        if (connect(fd, p->ai_addr, p->ai_addrlen) == 0) break;
        close(fd);
        fd = -1;
    }
    freeaddrinfo(res);
    if (fd < 0) return NULL;

    char req[512];
    int rl = snprintf(req, sizeof req,
                      "GET %s HTTP/1.0\r\nHost: %s:%d\r\nAccept: application/json\r\n"
                      "Connection: close\r\nUser-Agent: basalt-hud/" HUD_VERSION "\r\n\r\n",
                      path, host, port);
    if (send(fd, req, rl, 0) != rl) { close(fd); return NULL; }

    size_t cap = 65536, len = 0;
    char *buf = malloc(cap);
    if (!buf) { close(fd); return NULL; }

    for (;;) {
        if (len + 4096 + 1 > cap) {
            if (cap >= (8u << 20)) { free(buf); close(fd); return NULL; }
            cap *= 2;
            char *nb = realloc(buf, cap);
            if (!nb) { free(buf); close(fd); return NULL; }
            buf = nb;
        }
        ssize_t got = recv(fd, buf + len, cap - len - 1, 0);
        if (got < 0) { free(buf); close(fd); return NULL; }
        if (got == 0) break;
        len += (size_t)got;
    }
    close(fd);
    buf[len] = 0;

    char *body = strstr(buf, "\r\n\r\n");
    if (!body) { free(buf); return NULL; }
    body += 4;

    size_t blen = len - (size_t)(body - buf);
    char *out = malloc(blen + 1);
    if (!out) { free(buf); return NULL; }
    memcpy(out, body, blen);
    out[blen] = 0;
    free(buf);
    if (out_len) *out_len = blen;
    return out;
}

/* ------------------------------------------------------------------ 解析 */

static int read_of(const char *js, const jtok *t, int n, int req)
{
    double prompt = js_num(js, t, js_obj(js, t, n, req, "prompt_tokens"), 0);
    double reused = js_num(js, t, js_obj(js, t, n, req, "reused"), 0);
    return (int)(prompt - reused);
}

static void summarize(const char *js, size_t len, summary_t *s)
{
    memset(s, 0, sizeof *s);
    s->state = ST_OFFLINE;

    static jtok toks[20000];
    int n = js_parse(js, len, toks, (int)(sizeof toks / sizeof toks[0]));
    if (n <= 0) return;

    int live = js_obj(js, toks, n, 0, "live");
    int engine = js_obj(js, toks, n, 0, "engine");
    int reqs = js_obj(js, toks, n, 0, "requests");
    int hw = js_obj(js, toks, n, 0, "hardware");

    char state[32] = "idle";
    js_str(js, toks, js_obj(js, toks, n, live, "state"), state, sizeof state);
    js_str(js, toks, js_obj(js, toks, n, engine, "model"), s->model, sizeof s->model);
    s->queue = (int)js_num(js, toks, js_obj(js, toks, n, live, "queued"), 0);
    js_str(js, toks, js_obj(js, toks, n, live, "phase"), s->phase, sizeof s->phase);

    if (strcmp(state, "reading") == 0) s->state = ST_READING;
    else if (strcmp(state, "generating") == 0) s->state = ST_GENERATING;
    else if (strcmp(state, "loading") == 0) s->state = ST_LOADING;
    else s->state = ST_IDLE;

    double pre_mean = js_num(js, toks, js_obj(js, toks, n, live, "prefill_tok_s_mean"), -1);
    if (s->state == ST_READING && pre_mean > 0) {
        s->pp = pre_mean;
        s->pp_live = 1;
    }
    double tok_s = js_num(js, toks, js_obj(js, toks, n, live, "tok_s"), -1);
    if (s->state == ST_GENERATING && tok_s >= 0) {
        s->tg = tok_s;
        s->tg_live = 1;
    }

    /* 最近请求：数组按时间倒序，requests[0] 最新 */
    int first = js_arr(toks, n, reqs, 0);
    if (!s->pp_live) {
        for (int i = 0;; i++) {
            int r = js_arr(toks, n, reqs, i);
            if (r < 0) break;
            double ms = js_num(js, toks, js_obj(js, toks, n, r, "prompt_ms"), 0);
            int readn = read_of(js, toks, n, r);
            if (ms > 0 && readn >= MIN_READ) {
                s->pp = readn / (ms / 1000.0);
                break;
            }
        }
    }
    if (!s->tg_live) {
        for (int i = 0;; i++) {
            int r = js_arr(toks, n, reqs, i);
            if (r < 0) break;
            int d = js_obj(js, toks, n, r, "decode_tok_s");
            if (d >= 0) { s->tg = js_num(js, toks, d, 0); break; }
        }
    }
    (void)first;

    int gpus = js_obj(js, toks, n, hw, "gpus");
    int g0 = js_arr(toks, n, gpus, 0);
    if (g0 >= 0) {
        int util = js_obj(js, toks, n, g0, "util");
        int temp = js_obj(js, toks, n, g0, "temp");
        if (util >= 0 && temp >= 0)
            snprintf(s->gpu, sizeof s->gpu, "%d%% · %d°C",
                     (int)js_num(js, toks, util, 0), (int)js_num(js, toks, temp, 0));
        else if (util >= 0)
            snprintf(s->gpu, sizeof s->gpu, "%d%%", (int)js_num(js, toks, util, 0));
    }
}

/* ------------------------------------------------------------------ 绘制 */

static const char *FONT_UI = "Noto Sans CJK SC, Sans";
static const char *FONT_MONO = "Noto Sans Mono CJK SC, Monospace";

static void text_at(cairo_t *cr, const char *txt, double x, double y, double w, double h,
                    const char *font, double px, int bold,
                    double r, double g, double b, double a, int align_right)
{
    if (!txt || !*txt) return;
    PangoLayout *lay = pango_cairo_create_layout(cr);
    PangoFontDescription *fd = pango_font_description_new();
    pango_font_description_set_family(fd, font);
    pango_font_description_set_absolute_size(fd, px * PANGO_SCALE);
    pango_font_description_set_weight(fd, bold ? PANGO_WEIGHT_BOLD : PANGO_WEIGHT_NORMAL);
    pango_layout_set_font_description(lay, fd);
    pango_layout_set_text(lay, txt, -1);
    pango_layout_set_ellipsize(lay, PANGO_ELLIPSIZE_END);
    pango_layout_set_width(lay, (int)(w * PANGO_SCALE));
    pango_layout_set_alignment(lay, align_right ? PANGO_ALIGN_RIGHT : PANGO_ALIGN_LEFT);

    int tw, th;
    pango_layout_get_pixel_size(lay, &tw, &th);
    cairo_set_source_rgba(cr, r, g, b, a);
    cairo_move_to(cr, x, y + (h - th) / 2.0);
    pango_cairo_show_layout(cr, lay);

    pango_font_description_free(fd);
    g_object_unref(lay);
}

static void round_rect(cairo_t *cr, double x, double y, double w, double h, double r)
{
    cairo_new_sub_path(cr);
    cairo_arc(cr, x + w - r, y + r, r, -1.5708, 0);
    cairo_arc(cr, x + w - r, y + h - r, r, 0, 1.5708);
    cairo_arc(cr, x + r, y + h - r, r, 1.5708, 3.1416);
    cairo_arc(cr, x + r, y + r, r, 3.1416, 4.7124);
    cairo_close_path(cr);
}

static void draw_pin(cairo_t *cr, double cx, double cy, int on)
{
    if (on) cairo_set_source_rgba(cr, 0.345, 0.651, 1.0, 1.0);
    else    cairo_set_source_rgba(cr, 0.302, 0.329, 0.365, 1.0);

    /* 针头 */
    cairo_arc(cr, cx, cy - 3.2, 2.7, 0, 6.2832);
    cairo_fill(cr);
    /* 针身 */
    cairo_move_to(cr, cx - 1.9, cy - 0.6);
    cairo_line_to(cr, cx + 1.9, cy - 0.6);
    cairo_line_to(cr, cx + 0.8, cy + 2.2);
    cairo_line_to(cr, cx - 0.8, cy + 2.2);
    cairo_close_path(cr);
    cairo_fill(cr);
    /* 针尖 */
    cairo_move_to(cr, cx - 0.7, cy + 2.2);
    cairo_line_to(cr, cx + 0.7, cy + 2.2);
    cairo_line_to(cr, cx, cy + 5.0);
    cairo_close_path(cr);
    cairo_fill(cr);
}

static const char *state_text(int st)
{
    switch (st) {
    case ST_READING: return "读提示词";
    case ST_GENERATING: return "生成中";
    case ST_LOADING: return "加载中";
    case ST_OFFLINE: return "离线";
    default: return "空闲";
    }
}

static void fmt_rate(double v, int have, char *out, size_t cap)
{
    if (!have) { snprintf(out, cap, "—"); return; }
    if (v >= 10000) snprintf(out, cap, "%.0fk", v / 1000.0);
    else if (v >= 1000) snprintf(out, cap, "%.1fk", v / 1000.0);
    else if (v >= 10) snprintf(out, cap, "%.0f", v);
    else snprintf(out, cap, "%.1f", v);
}

static gboolean on_draw(GtkWidget *w, cairo_t *cr, gpointer data)
{
    (void)data;
    int W = gtk_widget_get_allocated_width(w);
    int H = gtk_widget_get_allocated_height(w);

    cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR);
    cairo_paint(cr);
    cairo_set_operator(cr, CAIRO_OPERATOR_OVER);

    for (int i = 6; i >= 3; i -= 3) {
        round_rect(cr, i, i, W - 2 * i, H - 2 * i, CARD_RADIUS);
        cairo_set_source_rgba(cr, 0, 0, 0, i == 6 ? 0.05 : 0.07);
        cairo_fill(cr);
    }
    round_rect(cr, 1, 1, W - 2, H - 2, CARD_RADIUS);
    cairo_set_source_rgba(cr, 0.055, 0.065, 0.078, 0.94);
    cairo_fill_preserve(cr);
    cairo_set_source_rgba(cr, 1, 1, 1, 0.09);
    cairo_set_line_width(cr, 1.0);
    cairo_stroke(cr);

    const summary_t *s = &g_sum;
    int off = (s->state == ST_OFFLINE);

    /* 状态点 */
    double dr = 4.0, dcx = 18, dcy = 19;
    if (off)                  cairo_set_source_rgba(cr, 0.973, 0.318, 0.286, 1);
    else if (s->tg_live)      cairo_set_source_rgba(cr, 0.247, 0.725, 0.314, 1);
    else if (s->pp_live)      cairo_set_source_rgba(cr, 0.345, 0.651, 1.0, 1);
    else                      cairo_set_source_rgba(cr, 0.282, 0.310, 0.345, 1);
    cairo_arc(cr, dcx, dcy, dr, 0, 6.2832);
    cairo_fill(cr);

    /* 标题：状态 · 模型 */
    char head[96];
    if (s->model[0]) snprintf(head, sizeof head, "%s · %.24s", state_text(s->state), s->model);
    else snprintf(head, sizeof head, "%s", state_text(s->state));
    text_at(cr, head, 27, 10, 150, 18, FONT_UI, 11, 0, 0.788, 0.816, 0.847, 1, 0);

    /* GPU */
    text_at(cr, s->gpu, W - 40 - 60, 10, 60, 18, FONT_UI, 11, 0, 0.545, 0.580, 0.620, 1, 1);

    /* 图钉 */
    draw_pin(cr, W - 19, 19, g_pinned);

    /* PP / TG 两行 */
    char vbuf[32];
    for (int row = 0; row < 2; row++) {
        double y = (row == 0) ? 36 : 66;
        int is_pp = (row == 0);
        double val = is_pp ? s->pp : s->tg;
        int live = is_pp ? s->pp_live : s->tg_live;
        int have = is_pp ? (s->pp_live || s->pp > 0) : (s->tg_live || s->tg > 0);

        text_at(cr, is_pp ? "PP" : "TG", 12, y, 22, 26, FONT_MONO, 10, 1, 0.545, 0.580, 0.620, 1, 0);
        text_at(cr, is_pp ? "提示词读取" : "生成", 36, y, 60, 26, FONT_UI, 10, 0, 0.431, 0.459, 0.490, 1, 0);

        fmt_rate(val, have, vbuf, sizeof vbuf);
        double r, g, b;
        if (off)        { r = 0.431; g = 0.459; b = 0.490; }
        else if (live)  { r = is_pp ? 0.345 : 0.247; g = is_pp ? 0.651 : 0.725; b = is_pp ? 1.0 : 0.314; }
        else            { r = 0.337; g = 0.365; b = 0.392; }
        text_at(cr, vbuf, W - 12 - 84 - 30, y, 84, 26, FONT_MONO, 21, 1, r, g, b, 1, 1);

        text_at(cr, "tok/s", W - 12 - 30, y, 30, 26, FONT_UI, 10, 0, 0.431, 0.459, 0.490, 1, 1);
    }

    /* 底部：走时时钟（证明在刷新）+ 空闲提示 */
    char clock[32];
    time_t now = time(NULL);
    struct tm tmv;
    localtime_r(&now, &tmv);
    strftime(clock, sizeof clock, "%H:%M:%S", &tmv);
    char foot[64];
    if (off) snprintf(foot, sizeof foot, "离线 · 重试中  %s", clock);
    else snprintf(foot, sizeof foot, "更新 %s", clock);
    text_at(cr, foot, 12, H - 22, 150, 14, FONT_UI, 9, 0, 0.302, 0.329, 0.357, 1, 0);

    if (!off && !s->pp_live && !s->tg_live && (s->pp > 0 || s->tg > 0))
        text_at(cr, "上次请求", W - 12 - 60, H - 22, 60, 14, FONT_UI, 9, 0, 0.302, 0.329, 0.357, 1, 1);

    return FALSE;
}

/* ------------------------------------------------------------------ 位置 */

static void save_state(void)
{
    int x = g_pos_x, y = g_pos_y;
    if (g_win && gtk_widget_get_visible(g_win)) {
        gtk_window_get_position(GTK_WINDOW(g_win), &x, &y);
        if (x || y) { g_pos_x = x; g_pos_y = y; }
        else { x = g_pos_x; y = g_pos_y; }
    }
    FILE *f = fopen(g_state_path, "w");
    if (!f) return;
    fprintf(f, "{\"x\": %d, \"y\": %d, \"pinned\": %s}\n",
            g_pos_x, g_pos_y, g_pinned ? "true" : "false");
    fclose(f);
}

static gboolean save_timer_cb(gpointer data)
{
    (void)data;
    g_save_timer = 0;
    save_state();
    return G_SOURCE_REMOVE;
}

static gboolean on_configure(GtkWidget *w, GdkEventConfigure *ev, gpointer data)
{
    (void)w; (void)data;
    if (!ev || !g_ready) return FALSE;
    if (g_save_timer) g_source_remove(g_save_timer);
    g_save_timer = g_timeout_add(400, save_timer_cb, NULL);
    return FALSE;
}

static void restore_state(void)
{
    g_pos_x = -1;
    g_pos_y = -1;
    g_pinned = 1;

    FILE *f = fopen(g_state_path, "r");
    if (f) {
        char buf[512];
        size_t n = fread(buf, 1, sizeof buf - 1, f);
        buf[n] = 0;
        fclose(f);
        char *p;
        if ((p = strstr(buf, "\"x\"")) && (p = strchr(p, ':'))) g_pos_x = (int)strtol(p + 1, NULL, 10);
        if ((p = strstr(buf, "\"y\"")) && (p = strchr(p, ':'))) g_pos_y = (int)strtol(p + 1, NULL, 10);
        if ((p = strstr(buf, "\"pinned\""))) g_pinned = strstr(p, "true") != NULL;
    }

    if (g_pos_x < 0 || g_pos_y < 0) {
        GdkDisplay *d = gdk_display_get_default();
        GdkMonitor *m = d ? gdk_display_get_primary_monitor(d) : NULL;
        GdkRectangle geo;
        if (m) {
            gdk_monitor_get_geometry(m, &geo);
            g_pos_x = geo.x + geo.width - CARD_W - 40;
            g_pos_y = geo.y + 60;
        } else {
            g_pos_x = 40;
            g_pos_y = 60;
        }
    }
}

/* ------------------------------------------------------------------ 数据 */

static gboolean update_ui(gpointer p)
{
    summary_t *s = p;
    g_sum = *s;
    g_free(s);
    if (g_win) {
        if (g_sum.phase[0]) gtk_widget_set_tooltip_text(g_win, g_sum.phase);
        else gtk_widget_set_tooltip_text(g_win, NULL);
        gtk_widget_queue_draw(g_win);
    }
    return G_SOURCE_REMOVE;
}

static void *poll_thread(void *arg)
{
    (void)arg;
    while (!g_stop) {
        size_t len = 0;
        char *json = http_get("127.0.0.1", 8080, "/metrics", &len);
        summary_t *s = g_new0(summary_t, 1);
        if (json) {
            summarize(json, len, s);
            free(json);
        } else {
            s->state = ST_OFFLINE;
        }
        g_idle_add(update_ui, s);
        for (int i = 0; i < g_interval_ms / 100 && !g_stop; i++) usleep(100000);
    }
    return NULL;
}

/* ------------------------------------------------------------------ 交互 */

static void apply_pin(int on)
{
    g_pinned = on;
    if (g_win) gtk_window_set_keep_above(GTK_WINDOW(g_win), on);
    if (g_win) gtk_widget_queue_draw(g_win);
}

static void on_quit(GtkMenuItem *item, gpointer data);

static gboolean in_pin_zone(int x, int y)
{
    int W = gtk_widget_get_allocated_width(g_win);
    return (x >= W - 34 && x <= W - 6 && y >= 4 && y <= 34);
}

static void reset_position(GtkMenuItem *item, gpointer data)
{
    (void)item; (void)data;
    GdkDisplay *d = gdk_display_get_default();
    GdkMonitor *m = d ? gdk_display_get_primary_monitor(d) : NULL;
    GdkRectangle geo;
    if (m) {
        gdk_monitor_get_geometry(m, &geo);
        g_pos_x = geo.x + geo.width - CARD_W - 40;
        g_pos_y = geo.y + 60;
    } else {
        g_pos_x = 40;
        g_pos_y = 60;
    }
    gtk_window_move(GTK_WINDOW(g_win), g_pos_x, g_pos_y);
    if (g_save_timer) g_source_remove(g_save_timer);
    g_save_timer = g_timeout_add(400, save_timer_cb, NULL);
}

static void toggle_pin_menu(GtkCheckMenuItem *item, gpointer data)
{
    (void)data;
    apply_pin(gtk_check_menu_item_get_active(item));
    save_state();
}

static gboolean on_button_press(GtkWidget *w, GdkEventButton *ev, gpointer data)
{
    (void)data;
    if (ev->button == 1) {
        if (in_pin_zone((int)ev->x, (int)ev->y)) {
            apply_pin(!g_pinned);
            save_state();
            return TRUE;
        }
        gtk_window_begin_move_drag(GTK_WINDOW(w), ev->button,
                                   (int)ev->x_root, (int)ev->y_root, ev->time);
        return TRUE;
    }
    if (ev->button == 3) {
        GtkWidget *menu = gtk_menu_new();
        GtkWidget *pin = gtk_check_menu_item_new_with_label("置顶");
        gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(pin), g_pinned);
        g_signal_connect(pin, "toggled", G_CALLBACK(toggle_pin_menu), NULL);
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), pin);

        GtkWidget *reset = gtk_menu_item_new_with_label("重置位置");
        g_signal_connect(reset, "activate", G_CALLBACK(reset_position), NULL);
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), reset);

        GtkWidget *quit = gtk_menu_item_new_with_label("退出");
        g_signal_connect(quit, "activate", G_CALLBACK(on_quit), NULL);
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), quit);

        gtk_widget_show_all(menu);
        gtk_menu_popup_at_pointer(GTK_MENU(menu), (GdkEvent *)ev);
        return TRUE;
    }
    return FALSE;
}

static void on_quit(GtkMenuItem *item, gpointer data)
{
    (void)item; (void)data;
    if (g_win) gtk_widget_destroy(g_win);
}

static gboolean on_key_press(GtkWidget *w, GdkEventKey *ev, gpointer data)
{
    (void)w; (void)data;
    if (ev->keyval == GDK_KEY_Escape) {
        gtk_widget_destroy(w);
        return TRUE;
    }
    return FALSE;
}

static gboolean reapply_position(gpointer data)
{
    (void)data;
    gtk_window_move(GTK_WINDOW(g_win), g_pos_x, g_pos_y);
    g_ready = 1;
    return G_SOURCE_REMOVE;
}

static void on_destroy(GtkWidget *w, gpointer data)
{
    (void)w; (void)data;
    if (g_save_timer) { g_source_remove(g_save_timer); g_save_timer = 0; }
    save_state();
    g_stop = 1;
    gtk_main_quit();
}

/* ------------------------------------------------------------------ 入口 */

/* 只允许一个实例：两个窗口叠在同一点，看起来像卡死。 */
static int acquire_lock(void)
{
    char path[600];
    snprintf(path, sizeof path, "%s/.config/basalt-hud.lock",
             getenv("HOME") ? getenv("HOME") : ".");
    g_lock_fd = open(path, O_CREAT | O_RDWR, 0644);
    if (g_lock_fd < 0) return 1;
    if (flock(g_lock_fd, LOCK_EX | LOCK_NB) != 0) {
        close(g_lock_fd);
        g_lock_fd = -1;
        return 0;
    }
    return 1;
}

static void usage(const char *argv0)
{
    printf("用法: %s [--version] [--reset]\n"
           "  Basalt 的 prefill / decode 吞吐悬浮小组件。\n"
           "  配置: ~/.config/basalt-hud.json（窗口位置与置顶状态）\n", argv0);
}

int main(int argc, char **argv)
{
    const char *home = getenv("HOME");
    snprintf(g_state_path, sizeof g_state_path, "%s/.config/basalt-hud.json",
             home ? home : ".");

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--version") == 0) { printf("basalt-hud %s\n", HUD_VERSION); return 0; }
        if (strcmp(argv[i], "--help") == 0 || strcmp(argv[i], "-h") == 0) { usage(argv[0]); return 0; }
        if (strcmp(argv[i], "--reset") == 0) { unlink(g_state_path); return 0; }
    }

    if (!acquire_lock()) {
        fprintf(stderr, "basalt-hud 已经在运行（同一时间只保留一个实例）。\n"
                        "先停掉旧的: pkill -x basalt-hud\n");
        return 0;
    }

    /* Wayland 不允许客户端自己定位窗口，也不支持 keep-above：走 Xwayland 才保得住
       拖动、位置记忆和置顶这三个行为（X11 会话下无影响）。 */
    if (!getenv("GDK_BACKEND")) setenv("GDK_BACKEND", "x11", 0);

    gtk_init(&argc, &argv);

    g_win = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(g_win), "Basalt HUD");
    gtk_window_set_decorated(GTK_WINDOW(g_win), FALSE);
    gtk_window_set_resizable(GTK_WINDOW(g_win), FALSE);
    gtk_window_set_skip_taskbar_hint(GTK_WINDOW(g_win), TRUE);
    gtk_window_set_skip_pager_hint(GTK_WINDOW(g_win), TRUE);
    gtk_window_set_type_hint(GTK_WINDOW(g_win), GDK_WINDOW_TYPE_HINT_UTILITY);
    gtk_widget_set_app_paintable(g_win, TRUE);
    gtk_window_set_default_size(GTK_WINDOW(g_win), CARD_W, CARD_H);
    gtk_widget_set_size_request(g_win, CARD_W, CARD_H);
    gtk_window_set_resizable(GTK_WINDOW(g_win), FALSE);

    GdkScreen *screen = gtk_widget_get_screen(g_win);
    GdkVisual *visual = gdk_screen_get_rgba_visual(screen);
    if (visual && gdk_screen_is_composited(screen)) gtk_widget_set_visual(g_win, visual);

    restore_state();
    apply_pin(g_pinned);

    gtk_widget_add_events(g_win, GDK_BUTTON_PRESS_MASK | GDK_BUTTON_RELEASE_MASK |
                                 GDK_POINTER_MOTION_MASK | GDK_KEY_PRESS_MASK);

    g_signal_connect(g_win, "draw", G_CALLBACK(on_draw), NULL);
    g_signal_connect(g_win, "button-press-event", G_CALLBACK(on_button_press), NULL);
    g_signal_connect(g_win, "key-press-event", G_CALLBACK(on_key_press), NULL);
    g_signal_connect(g_win, "configure-event", G_CALLBACK(on_configure), NULL);
    g_signal_connect(g_win, "destroy", G_CALLBACK(on_destroy), NULL);

    gtk_widget_show_all(g_win);
    gtk_window_move(GTK_WINDOW(g_win), g_pos_x, g_pos_y);
    g_idle_add(reapply_position, NULL);

    pthread_t th;
    if (pthread_create(&th, NULL, poll_thread, NULL) == 0) pthread_detach(th);

    gtk_main();

    g_stop = 1;
    return 0;
}

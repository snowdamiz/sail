#include <ghostty/vt.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    GhosttyTerminal terminal;
    GhosttyRenderState render;
    GhosttyRenderStateRowIterator rows;
    GhosttyRenderStateRowCells cells;
    GhosttyKeyEncoder key_encoder;
    GhosttyKeyEvent key_event;
    GhosttyColorRgb foreground;
    GhosttyColorRgb background;
} SailGhostty;

typedef struct {
    uint16_t cols, rows, cursor_x, cursor_y;
    uint32_t foreground, background, cursor, cursor_style, flags, dirty;
} SailFrame;

typedef struct {
    uint32_t foreground, background, wide, flags;
} SailCell;

#define TRY(call) do { GhosttyResult result = (call); if (result != GHOSTTY_SUCCESS) return result; } while (0)

static uint32_t rgb(GhosttyColorRgb color) {
    return ((uint32_t)color.r << 16) | ((uint32_t)color.g << 8) | color.b;
}

static GhosttyColorRgb color(uint32_t value) {
    return (GhosttyColorRgb){.r = value >> 16, .g = value >> 8, .b = value};
}

static GhosttyColorRgb faint(GhosttyColorRgb fg, GhosttyColorRgb bg) {
    return (GhosttyColorRgb){
        .r = (fg.r * 155 + bg.r * 100) / 255,
        .g = (fg.g * 155 + bg.g * 100) / 255,
        .b = (fg.b * 155 + bg.b * 100) / 255,
    };
}

void sail_ghostty_free(SailGhostty *engine) {
    if (!engine) return;
    ghostty_key_event_free(engine->key_event);
    ghostty_key_encoder_free(engine->key_encoder);
    ghostty_render_state_row_cells_free(engine->cells);
    ghostty_render_state_row_iterator_free(engine->rows);
    ghostty_render_state_free(engine->render);
    ghostty_terminal_free(engine->terminal);
    free(engine);
}

int32_t sail_ghostty_new(uint16_t cols, uint16_t rows, const uint8_t *revision,
                         size_t revision_len, SailGhostty **out) {
    GhosttyString build = {0};
    TRY(ghostty_build_info(GHOSTTY_BUILD_INFO_VERSION_BUILD, &build));
    if (build.len != revision_len || memcmp(build.ptr, revision, revision_len) != 0)
        return GHOSTTY_INVALID_VALUE;
    SailGhostty *engine = calloc(1, sizeof(*engine));
    if (!engine) return GHOSTTY_OUT_OF_MEMORY;
    GhosttyResult result = ghostty_terminal_new(NULL, &engine->terminal,
        (GhosttyTerminalOptions){.cols = cols, .rows = rows, .max_scrollback = 10000000});
    const bool blink = true;
    if (result == GHOSTTY_SUCCESS)
        result = ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK, &blink);
    if (result == GHOSTTY_SUCCESS)
        result = ghostty_render_state_new(NULL, &engine->render);
    if (result == GHOSTTY_SUCCESS)
        result = ghostty_render_state_row_iterator_new(NULL, &engine->rows);
    if (result == GHOSTTY_SUCCESS)
        result = ghostty_render_state_row_cells_new(NULL, &engine->cells);
    if (result == GHOSTTY_SUCCESS)
        result = ghostty_key_encoder_new(NULL, &engine->key_encoder);
    if (result == GHOSTTY_SUCCESS)
        result = ghostty_key_event_new(NULL, &engine->key_event);
    if (result != GHOSTTY_SUCCESS) {
        sail_ghostty_free(engine);
        return result;
    }
    *out = engine;
    return GHOSTTY_SUCCESS;
}

int32_t sail_ghostty_theme(SailGhostty *engine, uint32_t fg, uint32_t bg,
                           uint32_t cursor, const uint32_t *palette) {
    GhosttyColorRgb foreground = color(fg), background = color(bg), cursor_color = color(cursor);
    TRY(ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, &foreground));
    TRY(ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, &background));
    TRY(ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, &cursor_color));
    GhosttyColorRgb colors[256];
    TRY(ghostty_terminal_get(engine->terminal, GHOSTTY_TERMINAL_DATA_COLOR_PALETTE_DEFAULT, colors));
    for (size_t i = 0; i < 16; i++) colors[i] = color(palette[i]);
    return ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, colors);
}

void sail_ghostty_write(SailGhostty *engine, const uint8_t *data, size_t len) {
    ghostty_terminal_vt_write(engine->terminal, data, len);
}

int32_t sail_ghostty_reset(SailGhostty *engine) {
    ghostty_terminal_reset(engine->terminal);
    const bool blink = true;
    return ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK, &blink);
}

int32_t sail_ghostty_resize(SailGhostty *engine, uint16_t cols, uint16_t rows,
                            uint32_t width, uint32_t height) {
    return ghostty_terminal_resize(engine->terminal, cols, rows, width, height);
}

typedef struct {
    uint32_t key, action, unshifted;
    uint16_t mods, consumed_mods;
    uint8_t composing;
} SailKeyInput;

static bool mode_enabled(SailGhostty *engine, GhosttyMode mode) {
    bool enabled = false;
    return ghostty_terminal_mode_get(engine->terminal, mode, &enabled) == GHOSTTY_SUCCESS && enabled;
}

uint32_t sail_ghostty_input_modes(SailGhostty *engine) {
    uint8_t kitty_flags = 0;
    (void)ghostty_terminal_get(engine->terminal, GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS, &kitty_flags);
    return (uint32_t)mode_enabled(engine, GHOSTTY_MODE_BRACKETED_PASTE)
        | ((uint32_t)mode_enabled(engine, GHOSTTY_MODE_FOCUS_EVENT) << 1)
        | ((uint32_t)mode_enabled(engine, ghostty_mode_new(66, false)) << 2)
        | ((uint32_t)kitty_flags << 8);
}

int32_t sail_ghostty_encode_key(SailGhostty *engine, const SailKeyInput *input,
                               const uint8_t *text, size_t text_len,
                               uint8_t *output, size_t capacity, size_t *written) {
    if (input->key > GHOSTTY_KEY_PASTE || input->action > GHOSTTY_KEY_ACTION_REPEAT)
        return GHOSTTY_INVALID_VALUE;
    ghostty_key_encoder_setopt_from_terminal(engine->key_encoder, engine->terminal);
    ghostty_key_event_set_key(engine->key_event, (GhosttyKey)input->key);
    ghostty_key_event_set_action(engine->key_event, (GhosttyKeyAction)input->action);
    ghostty_key_event_set_mods(engine->key_event, input->mods);
    ghostty_key_event_set_consumed_mods(engine->key_event, input->consumed_mods);
    ghostty_key_event_set_composing(engine->key_event, input->composing != 0);
    ghostty_key_event_set_unshifted_codepoint(engine->key_event, input->unshifted);
    ghostty_key_event_set_utf8(engine->key_event, (const char *)text, text_len);
    GhosttyResult result = ghostty_key_encoder_encode(engine->key_encoder, engine->key_event,
        (char *)output, capacity, written);
    ghostty_key_event_set_utf8(engine->key_event, NULL, 0);
    return result;
}

int32_t sail_ghostty_encode_paste(SailGhostty *engine, uint8_t *text, size_t text_len,
                                 uint8_t *output, size_t capacity, size_t *written) {
    return ghostty_paste_encode((char *)text, text_len,
        mode_enabled(engine, GHOSTTY_MODE_BRACKETED_PASTE), (char *)output, capacity, written);
}

int32_t sail_ghostty_encode_focus(SailGhostty *engine, bool focused,
                                 uint8_t *output, size_t capacity, size_t *written) {
    *written = 0;
    if (!mode_enabled(engine, GHOSTTY_MODE_FOCUS_EVENT)) return GHOSTTY_SUCCESS;
    return ghostty_focus_encode(focused ? GHOSTTY_FOCUS_GAINED : GHOSTTY_FOCUS_LOST,
                                (char *)output, capacity, written);
}

static GhosttyResult point_ref(SailGhostty *engine, uint32_t tag, uint16_t col, uint32_t row,
                               GhosttyGridRef *ref) {
    GhosttyPoint point = {.tag = (GhosttyPointTag)tag,
                          .value.coordinate = {.x = col, .y = row}};
    return ghostty_terminal_grid_ref(engine->terminal, point, ref);
}

void sail_ghostty_scroll(SailGhostty *engine, int32_t delta) {
    ghostty_terminal_scroll_viewport(engine->terminal,
        (GhosttyTerminalScrollViewport){.tag = GHOSTTY_SCROLL_VIEWPORT_DELTA, .value.delta = delta});
}

void sail_ghostty_scroll_to_bottom(SailGhostty *engine) {
    ghostty_terminal_scroll_viewport(engine->terminal,
        (GhosttyTerminalScrollViewport){.tag = GHOSTTY_SCROLL_VIEWPORT_BOTTOM});
}

int32_t sail_ghostty_scrollbar(SailGhostty *engine, uint64_t *values) {
    GhosttyTerminalScrollbar bar = {0};
    TRY(ghostty_terminal_get(engine->terminal, GHOSTTY_TERMINAL_DATA_SCROLLBAR, &bar));
    values[0] = bar.total;
    values[1] = bar.offset;
    values[2] = bar.len;
    return GHOSTTY_SUCCESS;
}

int32_t sail_ghostty_viewport_active(SailGhostty *engine, bool *active) {
    return ghostty_terminal_get(engine->terminal, GHOSTTY_TERMINAL_DATA_VIEWPORT_ACTIVE, active);
}

int32_t sail_ghostty_viewport_to_screen(SailGhostty *engine, uint16_t col, uint32_t row,
                                       uint32_t *values) {
    GhosttyGridRef ref = {0};
    TRY(point_ref(engine, GHOSTTY_POINT_TAG_VIEWPORT, col, row, &ref));
    GhosttyPointCoordinate point = {0};
    TRY(ghostty_terminal_point_from_grid_ref(engine->terminal, &ref, GHOSTTY_POINT_TAG_SCREEN, &point));
    values[0] = point.x; values[1] = point.y;
    return GHOSTTY_SUCCESS;
}

int32_t sail_ghostty_set_selection(SailGhostty *engine, uint32_t tag,
                                  uint16_t start_col, uint32_t start_row,
                                  uint16_t end_col, uint32_t end_row) {
    GhosttySelection selection = GHOSTTY_INIT_SIZED(GhosttySelection);
    TRY(point_ref(engine, tag, start_col, start_row, &selection.start));
    TRY(point_ref(engine, tag, end_col, end_row, &selection.end));
    return ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_SELECTION, &selection);
}

int32_t sail_ghostty_select_at(SailGhostty *engine, uint16_t col, uint32_t row, bool line) {
    GhosttyGridRef ref = {0};
    TRY(point_ref(engine, GHOSTTY_POINT_TAG_VIEWPORT, col, row, &ref));
    GhosttySelection selection = GHOSTTY_INIT_SIZED(GhosttySelection);
    if (line) {
        GhosttyTerminalSelectLineOptions options = GHOSTTY_INIT_SIZED(GhosttyTerminalSelectLineOptions);
        options.ref = ref;
        TRY(ghostty_terminal_select_line(engine->terminal, &options, &selection));
    } else {
        GhosttyTerminalSelectWordOptions options = GHOSTTY_INIT_SIZED(GhosttyTerminalSelectWordOptions);
        options.ref = ref;
        TRY(ghostty_terminal_select_word(engine->terminal, &options, &selection));
    }
    return ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_SELECTION, &selection);
}

int32_t sail_ghostty_select_all(SailGhostty *engine) {
    GhosttySelection selection = GHOSTTY_INIT_SIZED(GhosttySelection);
    TRY(ghostty_terminal_select_all(engine->terminal, &selection));
    return ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_SELECTION, &selection);
}

int32_t sail_ghostty_clear_selection(SailGhostty *engine) {
    return ghostty_terminal_set(engine->terminal, GHOSTTY_TERMINAL_OPT_SELECTION, NULL);
}

int32_t sail_ghostty_selection_range(SailGhostty *engine, uint32_t *values) {
    GhosttySelection selection = GHOSTTY_INIT_SIZED(GhosttySelection);
    TRY(ghostty_terminal_get(engine->terminal, GHOSTTY_TERMINAL_DATA_SELECTION, &selection));
    GhosttyPointCoordinate start = {0}, end = {0};
    TRY(ghostty_terminal_point_from_grid_ref(engine->terminal, &selection.start, GHOSTTY_POINT_TAG_SCREEN, &start));
    TRY(ghostty_terminal_point_from_grid_ref(engine->terminal, &selection.end, GHOSTTY_POINT_TAG_SCREEN, &end));
    values[0] = start.x; values[1] = start.y;
    values[2] = end.x; values[3] = end.y;
    return GHOSTTY_SUCCESS;
}

int32_t sail_ghostty_selection_text(SailGhostty *engine, uint8_t *output,
                                   size_t capacity, size_t *written) {
    GhosttyTerminalSelectionFormatOptions options = GHOSTTY_INIT_SIZED(GhosttyTerminalSelectionFormatOptions);
    options.emit = GHOSTTY_FORMATTER_FORMAT_PLAIN;
    options.unwrap = true;
    options.trim = true;
    return ghostty_terminal_selection_format_buf(engine->terminal, options, output, capacity, written);
}

int32_t sail_ghostty_snapshot_begin(SailGhostty *engine, SailFrame *frame) {
    TRY(ghostty_render_state_update(engine->render, engine->terminal));
    GhosttyRenderStateColors colors = GHOSTTY_INIT_SIZED(GhosttyRenderStateColors);
    TRY(ghostty_render_state_colors_get(engine->render, &colors));
    engine->foreground = colors.foreground;
    engine->background = colors.background;
    *frame = (SailFrame){.foreground = rgb(colors.foreground), .background = rgb(colors.background),
        .cursor = rgb(colors.cursor_has_value ? colors.cursor : colors.foreground)};
    GhosttyRenderStateDirty dirty;
    GhosttyRenderStateCursorVisualStyle style;
    bool visible, blinking, in_viewport;
    TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_COLS, &frame->cols));
    TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_ROWS, &frame->rows));
    TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_DIRTY, &dirty));
    TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VISUAL_STYLE, &style));
    TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VISIBLE, &visible));
    TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_BLINKING, &blinking));
    TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_HAS_VALUE, &in_viewport));
    frame->dirty = dirty;
    frame->cursor_style = style;
    frame->flags = (visible && in_viewport) | ((uint32_t)blinking << 1) | ((uint32_t)in_viewport << 2);
    if (in_viewport) {
        TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_X, &frame->cursor_x));
        TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_Y, &frame->cursor_y));
    }
    return ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &engine->rows);
}

int32_t sail_ghostty_row_next(SailGhostty *engine, uint32_t *flags) {
    if (!ghostty_render_state_row_iterator_next(engine->rows)) return 1;
    GhosttyRow row;
    bool dirty, wrap, continuation;
    TRY(ghostty_render_state_row_get(engine->rows, GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY, &dirty));
    TRY(ghostty_render_state_row_get(engine->rows, GHOSTTY_RENDER_STATE_ROW_DATA_RAW, &row));
    TRY(ghostty_row_get(row, GHOSTTY_ROW_DATA_WRAP, &wrap));
    TRY(ghostty_row_get(row, GHOSTTY_ROW_DATA_WRAP_CONTINUATION, &continuation));
    *flags = dirty | ((uint32_t)wrap << 1) | ((uint32_t)continuation << 2);
    return ghostty_render_state_row_get(engine->rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &engine->cells);
}

bool sail_ghostty_cell_next(SailGhostty *engine) {
    return ghostty_render_state_row_cells_next(engine->cells);
}

int32_t sail_ghostty_cell_read(SailGhostty *engine, SailCell *out, uint8_t *text,
                               size_t capacity, size_t *length) {
    GhosttyStyle style = GHOSTTY_INIT_SIZED(GhosttyStyle);
    GhosttyCell raw;
    GhosttyCellWide wide;
    bool selected;
    TRY(ghostty_render_state_row_cells_get(engine->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &style));
    TRY(ghostty_render_state_row_cells_get(engine->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &raw));
    TRY(ghostty_cell_get(raw, GHOSTTY_CELL_DATA_WIDE, &wide));
    TRY(ghostty_render_state_row_cells_get(engine->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_SELECTED, &selected));
    GhosttyColorRgb fg = engine->foreground, bg = engine->background;
    GhosttyResult result = ghostty_render_state_row_cells_get(engine->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR, &fg);
    if (result == GHOSTTY_INVALID_VALUE) fg = engine->foreground;
    else if (result != GHOSTTY_SUCCESS) return result;
    result = ghostty_render_state_row_cells_get(engine->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR, &bg);
    if (result == GHOSTTY_INVALID_VALUE) bg = engine->background;
    else if (result != GHOSTTY_SUCCESS) return result;
    if (style.inverse) { GhosttyColorRgb swap = fg; fg = bg; bg = swap; }
    if (style.faint) fg = faint(fg, bg);
    *out = (SailCell){.foreground = rgb(fg), .background = rgb(bg), .wide = wide,
        .flags = style.bold | ((uint32_t)style.italic << 1) | ((uint32_t)style.invisible << 2) |
            ((uint32_t)style.strikethrough << 3) | ((uint32_t)style.overline << 4) |
            ((uint32_t)(style.underline != 0) << 5) | ((uint32_t)selected << 6)};
    GhosttyBuffer buffer = {.ptr = text, .cap = capacity, .len = 0};
    result = ghostty_render_state_row_cells_get(engine->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8, &buffer);
    *length = buffer.len;
    return result;
}

int32_t sail_ghostty_snapshot_end(SailGhostty *engine) {
    TRY(ghostty_render_state_get(engine->render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &engine->rows));
    bool row_dirty = false;
    while (ghostty_render_state_row_iterator_next(engine->rows))
        TRY(ghostty_render_state_row_set(engine->rows, GHOSTTY_RENDER_STATE_ROW_OPTION_DIRTY, &row_dirty));
    GhosttyRenderStateDirty dirty = GHOSTTY_RENDER_STATE_DIRTY_FALSE;
    return ghostty_render_state_set(engine->render, GHOSTTY_RENDER_STATE_OPTION_DIRTY, &dirty);
}

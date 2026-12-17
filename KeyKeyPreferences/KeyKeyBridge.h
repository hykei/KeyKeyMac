#ifndef KEYKEY_BRIDGE_H
#define KEYKEY_BRIDGE_H

#include <stddef.h>
#include <stdint.h>

typedef struct {
    uint8_t *ptr;
    size_t len;
    size_t cap;
} KkBytes;

void kk_bytes_free(KkBytes bytes);

int32_t kk_phrase_get_count(const uint8_t *db_ptr, size_t db_len);
KkBytes kk_phrase_get_all(const uint8_t *db_ptr, size_t db_len);
KkBytes kk_phrase_get_readings_for_char(
    const uint8_t *sys_db_ptr,
    size_t sys_db_len,
    const uint8_t *ch_ptr,
    size_t ch_len
);
int32_t kk_phrase_add_or_update(
    const uint8_t *db_ptr,
    size_t db_len,
    const uint8_t *phrase_ptr,
    size_t phrase_len,
    const uint8_t *reading_ptr,
    size_t reading_len
);
int32_t kk_phrase_delete_phrase(
    const uint8_t *db_ptr,
    size_t db_len,
    const uint8_t *phrase_ptr,
    size_t phrase_len,
    const uint8_t *reading_ptr,
    size_t reading_len
);
int32_t kk_phrase_import_file(
    const uint8_t *db_ptr,
    size_t db_len,
    const uint8_t *file_ptr,
    size_t file_len
);
int32_t kk_phrase_export_file(
    const uint8_t *db_ptr,
    size_t db_len,
    const uint8_t *file_ptr,
    size_t file_len
);

#endif

#pragma once

#include "rust/cxx.h"
#include <cstdint>

std::int32_t run_window(rust::Str initial_tab);
void activate_window(rust::Str tab);
void close_window();

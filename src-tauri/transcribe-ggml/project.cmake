# Force-includes rename.h into every C, C++ and Objective-C source of
# transcribe.cpp, so its private ggml can't collide with whisper.cpp's.
include_guard(GLOBAL)
add_compile_options("SHELL:-include ${CMAKE_CURRENT_LIST_DIR}/rename.h")

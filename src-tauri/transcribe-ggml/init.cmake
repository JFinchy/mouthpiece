# Initial-cache script for transcribe.cpp's CMake build, passed as
# `-C <this file>` through TRANSCRIBE_CMAKE_ARGS / CMAKE_ARGS (see
# .cargo/config.toml). It hooks project.cmake into every project() call.
set(CMAKE_PROJECT_INCLUDE "${CMAKE_CURRENT_LIST_DIR}/project.cmake" CACHE FILEPATH "" FORCE)

# Windows (MinGW-w64) build of AOSP fastboot with the byte-level progress patch.
#
# Sources come from nmeum/android-tools (vendor/ submodules pinned to the
# platform-tools release in ANDROID_VERSION). See build-windows.ps1.
#
#   cmake -S tools/fastboot -B <build> -G "MinGW Makefiles" \
#         -DFASTBOOT_SRC=<android-tools checkout> -DADBWINAPI_DIR=<dir with adb_api.h + libAdbWinApi.a>

cmake_minimum_required(VERSION 3.20)
project(fastboot-progress C CXX)

if(NOT WIN32)
	message(FATAL_ERROR "This build file is for Windows (MinGW-w64) only. On macOS build android-tools upstream with the patch applied.")
endif()

set(FASTBOOT_SRC "" CACHE PATH "android-tools checkout (contains vendor/)")
set(ADBWINAPI_DIR "" CACHE PATH "Directory holding AdbWinApi.dll and adb_api.h")
set(ANDROID_VERSION "37.0.1" CACHE STRING "platform-tools version reported by fastboot --version")
set(ANDROID_VENDOR "wrion-progress" CACHE STRING "Build id reported by fastboot --version")

if(NOT EXISTS "${FASTBOOT_SRC}/vendor/core/fastboot/fastboot.cpp")
	message(FATAL_ERROR "FASTBOOT_SRC does not point to an android-tools checkout: ${FASTBOOT_SRC}")
endif()
if(NOT EXISTS "${ADBWINAPI_DIR}/adb_api.h" OR NOT EXISTS "${ADBWINAPI_DIR}/libAdbWinApi.a")
	message(FATAL_ERROR "ADBWINAPI_DIR must contain adb_api.h and libAdbWinApi.a (import library made from AdbWinApi.dll): ${ADBWINAPI_DIR}")
endif()
# Google ships AdbWinApi.dll as a 32-bit DLL, so fastboot.exe must be 32-bit too.
if(NOT CMAKE_SIZEOF_VOID_P EQUAL 4)
	message(FATAL_ERROR "Use a 32-bit (i686) MinGW toolchain: the bundled AdbWinApi.dll is 32-bit.")
endif()

set(V "${FASTBOOT_SRC}/vendor")

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_EXTENSIONS ON)
set(CMAKE_CXX_STANDARD 23)
set(CMAKE_CXX_EXTENSIONS ON)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

# Same as AOSP's Windows host build: target Windows 7+, 64-bit off_t,
# POSIX-thread-safe libc functions, and no warnings-as-errors.
add_compile_definitions(
	_WIN32_WINNT=0x0601 WINVER=0x0601 NOMINMAX WIN32_LEAN_AND_MEAN
	_FILE_OFFSET_BITS=64 _POSIX_THREAD_SAFE_FUNCTIONS
	_GNU_SOURCE __USE_MINGW_ANSI_STDIO=1)
include_directories(${CMAKE_CURRENT_SOURCE_DIR}/compat)
add_compile_options(-Wno-attributes -Wno-deprecated-declarations)

configure_file(version.h.in ${CMAKE_BINARY_DIR}/gen/build/version.h @ONLY)
configure_file(platform_tools_version.h.in ${CMAKE_BINARY_DIR}/gen/platform_tools_version.h @ONLY)

# ---- third-party: fmt, boringssl (crypto only) -----------------------------
add_subdirectory(${V}/fmtlib ${CMAKE_BINARY_DIR}/fmtlib EXCLUDE_FROM_ALL)

set(BUILD_TESTING OFF CACHE BOOL "" FORCE)
set(OPENSSL_NO_ASM ON CACHE BOOL "" FORCE)
set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
add_subdirectory(${V}/boringssl ${CMAKE_BINARY_DIR}/boringssl EXCLUDE_FROM_ALL)

# ---- liblog -----------------------------------------------------------------
add_library(liblog STATIC
	${V}/logging/liblog/log_event_list.cpp
	${V}/logging/liblog/log_event_write.cpp
	${V}/logging/liblog/logger_name.cpp
	${V}/logging/liblog/logger_read.cpp
	${V}/logging/liblog/logger_write.cpp
	${V}/logging/liblog/logprint.cpp
	${V}/logging/liblog/properties.cpp)
target_compile_definitions(liblog PRIVATE LIBLOG_LOG_TAG=1006 FAKE_LOG_DEVICE=1)
target_include_directories(liblog PUBLIC
	${V}/core/include ${V}/logging/liblog/include ${V}/core/libcutils/include ${V}/libbase/include)

# ---- libbase ----------------------------------------------------------------
add_library(libbase STATIC
	${V}/libbase/chrono_utils.cpp
	${V}/libbase/file.cpp
	${V}/libbase/hex.cpp
	${V}/libbase/logging.cpp
	${V}/libbase/mapped_file.cpp
	${V}/libbase/parsebool.cpp
	${V}/libbase/parsenetaddress.cpp
	${V}/libbase/posix_strerror_r.cpp
	${V}/libbase/process.cpp
	${V}/libbase/properties.cpp
	${V}/libbase/result.cpp
	${V}/libbase/stringprintf.cpp
	${V}/libbase/strings.cpp
	${V}/libbase/threads.cpp
	${V}/libbase/errors_windows.cpp
	${V}/libbase/utf8.cpp)
target_include_directories(libbase PUBLIC ${V}/libbase/include ${V}/core/include)
target_link_libraries(libbase PUBLIC fmt::fmt liblog)

# ---- libcutils (only the parts fastboot's deps touch on Windows) ------------
add_library(libcutils STATIC
	${V}/core/libcutils/config_utils.cpp
	${V}/core/libcutils/load_file.cpp
	${V}/core/libcutils/native_handle.cpp
	${V}/core/libcutils/properties.cpp
	${V}/core/libcutils/record_stream.cpp
	${V}/core/libcutils/strlcpy.c
	${V}/core/libcutils/trace-host.cpp
	${V}/core/libcutils/ashmem-host.cpp
	${V}/core/libcutils/sockets.cpp
	${V}/core/libcutils/socket_inaddr_any_server_windows.cpp
	${V}/core/libcutils/socket_network_client_windows.cpp
	${V}/core/libcutils/sockets_windows.cpp)
target_include_directories(libcutils PRIVATE ${V}/logging/liblog/include ${V}/core/libutils/include)
target_include_directories(libcutils PUBLIC ${V}/core/libcutils/include ${V}/libbase/include)
target_link_libraries(libcutils PUBLIC libbase ws2_32)

# ---- libsparse --------------------------------------------------------------
add_library(libsparse STATIC
	${V}/core/libsparse/backed_block.cpp
	${V}/core/libsparse/output_file.cpp
	${V}/core/libsparse/sparse.cpp
	${V}/core/libsparse/sparse_crc32.cpp
	${V}/core/libsparse/sparse_err.cpp
	${V}/core/libsparse/sparse_read.cpp)
target_include_directories(libsparse PUBLIC ${V}/core/libsparse/include ${V}/libbase/include)
target_link_libraries(libsparse PUBLIC libbase z)

# ---- libziparchive ----------------------------------------------------------
add_library(libzip STATIC
	${V}/libziparchive/zip_archive.cc
	${V}/libziparchive/zip_archive_stream_entry.cc
	${V}/libziparchive/zip_cd_entry_map.cc
	${V}/libziparchive/zip_error.cpp
	${V}/libziparchive/zip_writer.cc)
target_compile_definitions(libzip PRIVATE ZLIB_CONST)
target_compile_options(libzip PRIVATE -mno-ms-bitfields)
target_include_directories(libzip PUBLIC
	${V}/libziparchive/include ${V}/libziparchive/incfs_support/include
	${V}/core/include ${V}/logging/liblog/include ${V}/libbase/include)
target_link_libraries(libzip PUBLIC libbase z)

# ---- liblp ------------------------------------------------------------------
add_library(liblp STATIC
	${V}/fs_mgr/liblp/builder.cpp
	${V}/fs_mgr/liblp/super_layout_builder.cpp
	${V}/fs_mgr/liblp/images.cpp
	${V}/fs_mgr/liblp/partition_opener.cpp
	${V}/fs_mgr/liblp/property_fetcher.cpp
	${V}/fs_mgr/liblp/reader.cpp
	${V}/fs_mgr/liblp/utility.cpp
	${V}/fs_mgr/liblp/writer.cpp)
target_include_directories(liblp PRIVATE ${V}/boringssl/include ${V}/extras/ext4_utils/include)
target_include_directories(liblp PUBLIC ${V}/fs_mgr/liblp/include ${V}/fs_mgr/libstorage_literals)
target_link_libraries(liblp PUBLIC libbase libsparse crypto z)

# ---- libdiagnose_usb --------------------------------------------------------
add_library(libdiagnoseusb STATIC ${V}/core/diagnose_usb/diagnose_usb.cpp)
target_include_directories(libdiagnoseusb PUBLIC ${V}/core/diagnose_usb/include ${V}/core/include ${V}/libbase/include)
target_link_libraries(libdiagnoseusb PUBLIC libbase)

# ---- fastboot ---------------------------------------------------------------
set(FB ${V}/core/fastboot)
add_executable(fastboot
	${FB}/bootimg_utils.cpp
	${FB}/fastboot.cpp
	${FB}/fastboot_driver.cpp
	${FB}/filesystem.cpp
	${FB}/fs.cpp
	${FB}/h2h_workaround.cpp
	${FB}/main.cpp
	${FB}/socket.cpp
	${FB}/storage.cpp
	${FB}/super_flash_helper.cpp
	${FB}/task.cpp
	${FB}/tcp.cpp
	${FB}/udp.cpp
	${FB}/vendor_boot_img_utils.cpp
	${FB}/util.cpp
	${FB}/transfer_progress.cpp
	${FB}/usb_windows.cpp)
target_include_directories(fastboot PRIVATE
	${CMAKE_BINARY_DIR}/gen
	${ADBWINAPI_DIR}
	${V}/libbase/include ${V}/core/include ${V}/core/libsparse/include
	${V}/mkbootimg/include/bootimg
	${V}/fs_mgr/liblp/include ${V}/fs_mgr/libstorage_literals ${V}/avb)
target_compile_definitions(fastboot PRIVATE ANDROID_BASE_UNIQUE_FD_DISABLE_IMPLICIT_CONVERSION)
target_link_libraries(fastboot PRIVATE
	libzip libsparse liblp libdiagnoseusb libcutils liblog libbase crypto z
	"${ADBWINAPI_DIR}/libAdbWinApi.a" ws2_32)
# Single self-contained exe like Google's build: no libstdc++/libgcc/winpthread DLLs.
target_link_options(fastboot PRIVATE -static -static-libgcc -static-libstdc++)

# ---- img2simg (with the libsparse progress patch) ---------------------------
add_executable(img2simg ${V}/core/libsparse/img2simg.cpp)
target_link_libraries(img2simg PRIVATE libsparse libbase z)
target_link_options(img2simg PRIVATE -static -static-libgcc -static-libstdc++)

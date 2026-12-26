# The Java side of the client on Windows: libjnivm and upstream's classes over
# it, from native/. The Linux-only parts of native/ (the bionic linker, audio)
# are not built here.
cmake_minimum_required(VERSION 3.16)
project(cordial_java LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(NATIVE ${CMAKE_CURRENT_SOURCE_DIR}/../native)

set(JNIVM_ENABLE_DEBUG ON CACHE BOOL "" FORCE)
set(JNIVM_ENABLE_TRACE OFF CACHE BOOL "" FORCE)
set(JNIVM_ENABLE_TESTS OFF CACHE BOOL "" FORCE)
set(JNIVM_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)

add_library(logger STATIC ${NATIVE}/jnivm_logger/log.cpp)
target_include_directories(logger PUBLIC ${NATIVE}/jnivm_logger)

add_subdirectory(${CMAKE_CURRENT_SOURCE_DIR}/../third_party/libjnivm libjnivm EXCLUDE_FROM_ALL)

set(SOURCES jni_shim android_classes game_activity init_params accessibility cookies audio_classes
    deeplink clipboard permissions_transport local_storage legacy_stdio platform_classes battery
    unanswered_classes quote_interface)
list(TRANSFORM SOURCES PREPEND ${NATIVE}/)
list(TRANSFORM SOURCES APPEND .cpp)

# Tonic names itself Tonic where upstream names Cordial: the device and app
# names these files give Roblox. Copies are changed, so upstream's own files
# stay as they are for the next merge. A file that no longer holds the name
# stops the build rather than quietly going back to Cordial.
set(NAMED init_params android_classes unanswered_classes)
foreach(name ${NAMED})
  set(from ${NATIVE}/${name}.cpp)
  file(READ ${from} text)
  string(REPLACE "\"Cordial\"" "\"Tonic\"" text "${text}")
  string(REPLACE "\"cordial\"" "\"tonic\"" text "${text}")
  string(REPLACE "Cordial)" "Tonic)" text "${text}")
  string(REPLACE "Cordial RobloxApp" "Tonic RobloxApp" text "${text}")
  if(NOT text MATCHES "Tonic")
    message(FATAL_ERROR "${from} no longer names Cordial: update native-win/CMakeLists.txt")
  endif()
  set(to ${CMAKE_CURRENT_BINARY_DIR}/named/${name}.cpp)
  file(WRITE ${to}.in "${text}")
  configure_file(${to}.in ${to} COPYONLY)
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${from})
  list(REMOVE_ITEM SOURCES ${from})
  list(APPEND SOURCES ${to})
endforeach()
add_library(cordial_java STATIC ${SOURCES})
target_include_directories(cordial_java PRIVATE ${NATIVE})
target_link_libraries(cordial_java PUBLIC jnivm)
add_library(cordial_java_host STATIC host_stubs.cpp)
if(WIN32)
  target_sources(cordial_java_host PRIVATE wave_out.cpp)
endif()
target_include_directories(cordial_java_host PRIVATE ${NATIVE})

# Headers standing in for the few Linux ones those files include.
if(WIN32)
  target_include_directories(cordial_java PRIVATE ${CMAKE_CURRENT_SOURCE_DIR}/compat)
  target_include_directories(cordial_java_host PRIVATE ${CMAKE_CURRENT_SOURCE_DIR}/compat)
endif()

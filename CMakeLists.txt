idf_component_register(
    INCLUDE_DIRS "include"
    REQUIRES lwip freertos
)

set(GPRINT_LIB "${CMAKE_CURRENT_LIST_DIR}/target/riscv32imac-unknown-none-elf/release/libgprint.a")

if(EXISTS "${GPRINT_LIB}")
    add_prebuilt_library(gprint_rust "${GPRINT_LIB}" REQUIRES lwip freertos)
    target_link_libraries(${COMPONENT_LIB} INTERFACE gprint_rust)
else()
    message(WARNING "Missing ${GPRINT_LIB}. Build it with: cargo rustc --lib --target riscv32imac-unknown-none-elf --release --features freertos-runtime --crate-type staticlib --offline")
endif()

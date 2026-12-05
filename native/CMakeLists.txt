# Included from the pinned libsession tree by scripts/build-native.sh.
add_executable(s05-client ${CMAKE_CURRENT_LIST_DIR}/client.cpp ${CMAKE_CURRENT_LIST_DIR}/send-state.cpp)
target_link_libraries(s05-client PRIVATE libsession::client)

add_executable(envelope-check ${CMAKE_CURRENT_LIST_DIR}/envelope-check.cpp)
target_link_libraries(envelope-check PRIVATE libsession::client)

add_executable(send-state-test ${CMAKE_CURRENT_LIST_DIR}/send-state-test.cpp ${CMAKE_CURRENT_LIST_DIR}/send-state.cpp)
target_link_libraries(send-state-test PRIVATE libsession::client)

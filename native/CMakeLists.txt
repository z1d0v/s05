# Included from the pinned libsession tree by scripts/build-native.sh.
add_executable(session-client ${CMAKE_CURRENT_LIST_DIR}/client.cpp ${CMAKE_CURRENT_LIST_DIR}/send-state.cpp)
target_link_libraries(session-client PRIVATE libsession::client)

add_executable(envelope-check ${CMAKE_CURRENT_LIST_DIR}/envelope-check.cpp)
target_link_libraries(envelope-check PRIVATE libsession::client)

add_executable(send-state-test ${CMAKE_CURRENT_LIST_DIR}/send-state-test.cpp ${CMAKE_CURRENT_LIST_DIR}/send-state.cpp)
target_link_libraries(send-state-test PRIVATE libsession::client)

add_executable(quic-pause-test ${CMAKE_CURRENT_LIST_DIR}/quic-pause-test.cpp ${CMAKE_CURRENT_LIST_DIR}/send-state.cpp)
target_link_libraries(quic-pause-test PRIVATE libsession::client)

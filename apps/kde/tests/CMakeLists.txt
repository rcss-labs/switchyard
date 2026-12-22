function(sy_test name)
    add_executable(${name} ${name}.cpp)
    target_link_libraries(${name} PRIVATE ${ARGN} Qt6::Test)
    add_test(NAME ${name} COMMAND ${name})
    set_tests_properties(${name} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 120)
endfunction()

sy_test(tst_wire switchyard_client)
sy_test(tst_client switchyard_client switchyard_testing)
sy_test(tst_models switchyard_client)
sy_test(tst_markdown switchyard_client)
sy_test(tst_links switchyard_client)
sy_test(tst_insight switchyard_client)
sy_test(tst_terminal switchyard_kde)
sy_test(tst_controller switchyard_kde switchyard_testing)

add_executable(tst_qml tst_qml.cpp)
target_link_libraries(tst_qml PRIVATE switchyard_kde switchyard_testing switchyard_ui switchyard_uiplugin Qt6::Test Qt6::QuickWidgets Qt6::QuickControls2 Qt6::Widgets)
add_test(NAME tst_qml COMMAND tst_qml)
set_tests_properties(tst_qml PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_QUICK_BACKEND=software" TIMEOUT 300)

add_executable(tst_restore tst_restore.cpp)
target_link_libraries(tst_restore PRIVATE switchyard_kde switchyard_testing switchyard_ui switchyard_uiplugin Qt6::Test Qt6::QuickWidgets Qt6::QuickControls2 Qt6::Widgets)
add_test(NAME tst_restore COMMAND tst_restore)
set_tests_properties(tst_restore PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_QUICK_BACKEND=software" TIMEOUT 200)

# Runs the app against the real Core; driven by scripts/e2e-core.sh (it skips without that setup), so it is not a ctest test.
add_executable(tst_e2e tst_e2e.cpp)
target_link_libraries(tst_e2e PRIVATE switchyard_kde switchyard_ui switchyard_uiplugin Qt6::Test Qt6::QuickWidgets Qt6::QuickControls2 Qt6::Widgets)

# The real `yard run` in a real Konsole part against the fake Core. Skips without the yard binary (SY_YARD).
add_executable(tst_direct tst_direct.cpp)
target_link_libraries(tst_direct PRIVATE switchyard_kde switchyard_testing switchyard_ui switchyard_uiplugin Qt6::Test Qt6::QuickWidgets Qt6::QuickControls2 Qt6::Widgets)
add_test(NAME tst_direct COMMAND tst_direct)
set_tests_properties(tst_direct PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_QUICK_BACKEND=software" TIMEOUT 200)

# The real Core with the direct terminal on; driven by scripts/e2e-direct.sh (skips without that setup), so not a ctest test.
add_executable(tst_e2e_direct tst_e2e_direct.cpp)
target_link_libraries(tst_e2e_direct PRIVATE switchyard_kde switchyard_ui switchyard_uiplugin Qt6::Test Qt6::QuickWidgets Qt6::QuickControls2 Qt6::Widgets)

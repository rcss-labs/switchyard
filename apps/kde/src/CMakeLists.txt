# Wire types, socket client and models. Depends on Qt Core/Network/Gui only, so it is testable without KDE.
add_library(switchyard_client STATIC
    client/wire.cpp
    client/wire.h
    client/coreclient.cpp
    client/coreclient.h
    models/listmodels.cpp
    models/listmodels.h
)
target_include_directories(switchyard_client PUBLIC ${CMAKE_CURRENT_SOURCE_DIR})
target_link_libraries(switchyard_client PUBLIC Qt6::Core Qt6::Network Qt6::Gui)
set_target_properties(switchyard_client PROPERTIES POSITION_INDEPENDENT_CODE ON)

# In-process fake of Switchyard Core for tests, screenshots and the `switchyard-fake-core` tool.
add_library(switchyard_testing STATIC testing/fakeserver.cpp testing/fakeserver.h testing/fakedaemon.cpp testing/fakedaemon.h)
target_link_libraries(switchyard_testing PUBLIC switchyard_client)

# Qt Widgets + KDE Frameworks layer: terminals, tray, notifications, wallet.
add_library(switchyard_kde STATIC
    app/terminalhost.cpp app/terminalhost.h
    app/appcontroller.cpp app/appcontroller.h
    app/adminauth.cpp app/adminauth.h
)
target_link_libraries(switchyard_kde PUBLIC switchyard_client Qt6::Widgets Qt6::Qml Qt6::Quick KF6::Parts KF6::Wallet)
set_target_properties(switchyard_kde PROPERTIES POSITION_INDEPENDENT_CODE ON)

add_executable(switchyard-fake-core testing/fakecore_main.cpp)
target_link_libraries(switchyard-fake-core PRIVATE switchyard_testing Qt6::Core)

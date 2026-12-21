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
add_library(switchyard_testing STATIC testing/fakeserver.cpp testing/fakeserver.h)
target_link_libraries(switchyard_testing PUBLIC switchyard_client)

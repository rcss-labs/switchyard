# Wire types, socket client and models. Depends on Qt Core/Network/Gui only, so it is testable without KDE.
add_library(switchyard_client STATIC
    client/wire.cpp client/markdown.cpp client/markdown.h client/links.cpp client/links.h
    client/wire.h
    client/coreclient.cpp
    client/coreclient.h
    client/oneshotcall.cpp client/oneshotcall.h
    models/listmodels.cpp
    models/listmodels.h
    models/insight.cpp models/insight.h models/rowsmodel.cpp models/rowsmodel.h
    models/insightcontrollers.cpp models/insightcontrollers.h
    models/suggest.cpp models/suggest.h
    models/question.cpp models/question.h models/questionscontroller.cpp models/questionscontroller.h
    models/questionspage.cpp models/questionspage.h
    models/jump.cpp models/jump.h
    models/agentkinds.cpp models/agentkinds.h
    models/noticeplan.cpp models/noticeplan.h
    models/itemactions.cpp models/itemactions.h
    models/templates.cpp models/templates.h
    models/startplan.cpp models/startplan.h
    models/plainterminals.cpp models/plainterminals.h
    models/pulls.cpp models/pulls.h
    models/search.cpp models/search.h
    models/progress.cpp models/progress.h
    models/circles.cpp models/circles.h
    models/limits.cpp models/limits.h
    models/engineswitch.cpp models/engineswitch.h
    models/collisions.cpp models/collisions.h
    models/tell.cpp models/tell.h
    models/attachments.cpp models/attachments.h
    models/teach.cpp models/teach.h
    models/copies.cpp models/copies.h
    models/instruments.cpp models/instruments.h
    models/plan.cpp models/plan.h
    models/boards.cpp models/boards.h
    models/timeline.cpp models/timeline.h
    models/tunnels.cpp models/tunnels.h
    models/servers.cpp models/servers.h
    models/routines.cpp models/routines.h
    models/logreader.cpp models/logreader.h
    models/ticketcheck.cpp models/ticketcheck.h
    models/markdownblocks.cpp models/markdownblocks.h models/inboxreader.cpp models/inboxreader.h
    models/telemetry.cpp models/telemetry.h
    models/connectors.cpp models/connectors.h models/connectorscontroller.cpp models/connectorscontroller.h
    models/calendar.cpp models/calendar.h models/hold.cpp models/hold.h
    models/workerslayout.cpp models/workerslayout.h models/workerscontroller.cpp models/workerscontroller.h
)
target_include_directories(switchyard_client PUBLIC ${CMAKE_CURRENT_SOURCE_DIR})
target_link_libraries(switchyard_client PUBLIC Qt6::Core Qt6::Network Qt6::Gui)
set_target_properties(switchyard_client PROPERTIES POSITION_INDEPENDENT_CODE ON)

if(BUILD_TESTING)
    # In-process fake of Switchyard Core for tests, screenshots and the `switchyard-fake-core` tool.
    add_library(switchyard_testing STATIC testing/fakeserver.cpp testing/fakeserver.h testing/fakedaemon.cpp testing/fakedaemon.h testing/fakeinbox.cpp testing/fakefollow.cpp testing/fake012.cpp testing/fake013.cpp testing/fakecopies.cpp testing/fakeplan.cpp testing/fake015.cpp testing/fake019.cpp testing/fakeservers.cpp testing/fakeroutines.cpp testing/fakekinds.cpp testing/faketelemetry.cpp testing/fakecalendar.cpp testing/fakeswitch.cpp testing/fakeboards.cpp)
    target_compile_definitions(switchyard_testing PRIVATE SY_PLAN_FIXTURES="${CMAKE_CURRENT_SOURCE_DIR}/../../../crates/core/tests/fixtures")
    target_compile_definitions(switchyard_testing PRIVATE SY_PROTO_FIXTURES="${CMAKE_CURRENT_SOURCE_DIR}/../../../crates/proto/tests/fixtures")
    target_link_libraries(switchyard_testing PUBLIC switchyard_client)
    target_compile_definitions(switchyard_testing PRIVATE SY_PROTO_FIXTURES="${CMAKE_CURRENT_SOURCE_DIR}/../../../crates/proto/tests/fixtures")
    target_compile_definitions(switchyard_testing PRIVATE SY_FIXTURES="${CMAKE_CURRENT_SOURCE_DIR}/../../../crates/core/tests/fixtures")
    add_executable(switchyard-fake-core testing/fakecore_main.cpp)
    target_link_libraries(switchyard-fake-core PRIVATE switchyard_testing Qt6::Core)
endif()

# Qt Widgets + KDE Frameworks layer: terminals, tray, notifications.
add_library(switchyard_kde STATIC
    app/terminalhost.cpp app/terminalhost.h
    app/viewstate.cpp app/viewstate.h
    app/appcontroller.cpp app/appcontroller.h
    app/terminalbridge.cpp app/terminalbridge.h
    app/terminalslot.cpp app/terminalslot.h
    app/diffhighlighter.h
    app/mainwindow.cpp app/mainwindow.h
    app/graphs.cpp app/graphs.h
    app/themeapplier.cpp app/themeapplier.h
    app/singleinstance.cpp app/singleinstance.h
    app/place.cpp app/place.h
)
target_link_libraries(switchyard_kde PUBLIC switchyard_client Qt6::DBus Qt6::Widgets Qt6::Qml Qt6::Quick Qt6::QuickWidgets KF6::Parts KF6::Notifications KF6::StatusNotifierItem KF6::CoreAddons KF6::ColorScheme KF6::WindowSystem)
set_target_properties(switchyard_kde PROPERTIES POSITION_INDEPENDENT_CODE ON)
# Our two colour schemes, built in so the colours never depend on installed files.
qt_add_resources(switchyard_kde switchyard_colors PREFIX /colors BASE ${CMAKE_CURRENT_SOURCE_DIR}/../data/colors
    FILES ../data/colors/SwitchyardLight.colors ../data/colors/SwitchyardDark.colors)


# The QML UI as a static module (URI Switchyard), also loaded by the QML tests.
set_source_files_properties(qml/Brand.qml qml/Look.qml PROPERTIES QT_QML_SINGLETON_TYPE TRUE)
# Files live in qml/ but the module is flat: alias each to its base name so qrc:/qt/qml/Switchyard/Main.qml works.
file(GLOB SY_QML_FILES RELATIVE ${CMAKE_CURRENT_SOURCE_DIR} CONFIGURE_DEPENDS qml/*.qml)
foreach(f ${SY_QML_FILES})
    get_filename_component(n ${f} NAME)
    set_source_files_properties(${f} PROPERTIES QT_RESOURCE_ALIAS ${n})
endforeach()
qt_add_qml_module(switchyard_ui
    STATIC
    URI Switchyard
    NO_CACHEGEN # AOT-compiled QML links Qt private symbols and pins the package to one exact Qt build
    VERSION 1.0
    RESOURCE_PREFIX /qt/qml
    QML_FILES
        qml/Look.qml qml/Words.qml qml/Glyph.qml qml/ActionButton.qml qml/Pill.qml qml/Toggle.qml qml/EntryField.qml qml/EntryArea.qml
        qml/Dropdown.qml qml/Segments.qml qml/Card.qml qml/SettingRow.qml qml/NavRow.qml qml/PageHeader.qml qml/PageBody.qml
        qml/ThinBar.qml qml/AnswerChoice.qml qml/EmptyNote.qml
        qml/FilterBar.qml qml/ToggleOption.qml qml/SearchBox.qml
        qml/SwitchRow.qml qml/Labeled.qml qml/FolderButton.qml qml/WebLink.qml
        qml/Tick.qml qml/ProgressLine.qml qml/LabeledField.qml qml/EditableDropdown.qml
        qml/AgentBanner.qml qml/QuestionDropdown.qml
        qml/Badge.qml
        qml/TextBlock.qml
        qml/MarkdownView.qml
        qml/ExtensionDetail.qml
        qml/ExtensionConfirmDialog.qml
        qml/MarketplacesDialog.qml
        qml/InstallPluginDialog.qml
        qml/SkillsPage.qml
        qml/AgentHeader.qml
        qml/AgentPage.qml
        qml/AgentPanel.qml
        qml/AgentPanelStrip.qml
        qml/AgentSheet.qml
        qml/AgentsPane.qml
        qml/AskBody.qml
        qml/QuestionsPage.qml
        qml/FinishedTurn.qml
        qml/Brand.qml
        qml/BriefTab.qml
        qml/Chip.qml
        qml/ColourMenu.qml
        qml/AwsCard.qml qml/CommandText.qml
        qml/CalendarCard.qml qml/HoldRow.qml
        qml/ConnectorCard.qml
        qml/ConnectorForm.qml
        qml/FormField.qml
        qml/ProgramRow.qml qml/KindDropdown.qml qml/KindNotes.qml
        qml/CredentialsPane.qml
        qml/DialogButtons.qml
        qml/DiffTab.qml
        qml/DiscardDialog.qml
        qml/RemoveDialog.qml
        qml/DisconnectedPane.qml
        qml/FinishDialog.qml
        qml/FinishPane.qml
        qml/GeneralPane.qml
        qml/DesktopSearchSection.qml
        qml/GraduateDialog.qml
        qml/HostsPane.qml
        qml/InboxRow.qml
        qml/ItemActionButton.qml
        qml/ItemComment.qml
        qml/PullTab.qml qml/ProgressBar.qml qml/ProgressList.qml qml/ReadyCard.qml qml/AttachmentChips.qml qml/TeachPage.qml qml/TellField.qml qml/CirclesBar.qml qml/AgentNotices.qml qml/CircleTries.qml qml/CollisionCard.qml qml/CollisionsPanel.qml qml/CollisionDiff.qml qml/LimitSwitch.qml qml/LimitsCard.qml qml/PlanPage.qml qml/PlanGoal.qml qml/PlanAgents.qml qml/PlanAgent.qml qml/BoardsPage.qml qml/BoardColumn.qml qml/BoardChoices.qml qml/TimelinePage.qml qml/TunnelsCard.qml qml/ServersTab.qml qml/ServerRow.qml qml/ServerDialogs.qml qml/ConnectionsPane.qml qml/RoutinesPage.qml qml/RoutineCard.qml qml/RoutineForm.qml qml/ServerForm.qml qml/DatabaseForm.qml qml/AgentPicker.qml qml/LogReaderPage.qml
        qml/CopiesPane.qml qml/CopiesConfirmDialog.qml qml/CopyRemovedBar.qml
        qml/TelemetryPane.qml
        qml/AccountMarks.qml qml/AccountLine.qml qml/WorksAs.qml qml/PlainLine.qml qml/FilesTab.qml qml/EnvironmentTab.qml qml/BundlesTab.qml qml/BranchesPage.qml qml/LeftRunning.qml qml/InsightSettings.qml
        qml/ContinueButtons.qml
        qml/SearchIndexDialog.qml
        qml/SearchPage.qml qml/ConversationList.qml
        qml/EngineTabs.qml qml/EngineSheet.qml qml/PausedEngine.qml
        qml/LimitOffers.qml qml/SwitchBar.qml qml/EnginePicker.qml
        qml/OnLimitChoice.qml qml/AgentLimitChoice.qml
        qml/StartSheet.qml
        qml/TemplateCards.qml
        qml/TemplateDialog.qml
        qml/TemplateEditor.qml
        qml/TemplatesPane.qml
        qml/JumpField.qml
        qml/InboxBlock.qml
        qml/ToneChip.qml
        qml/InboxDetail.qml
        qml/Panel.qml
        qml/FigureTile.qml
        qml/FactRow.qml
        qml/MiniGraph.qml
        qml/RoundGauge.qml
        qml/DataTable.qml
        qml/UsageChart.qml
        qml/UsagePage.qml
        qml/MachineGraphCard.qml
        qml/MachinePage.qml
        qml/ModelDetail.qml
        qml/ContainerDetail.qml
        qml/UnsavedDialog.qml
        qml/QuitDialog.qml
        qml/UnsavedGuard.qml
        qml/ToolFilesPane.qml
        qml/InboxPage.qml
        qml/InfoTab.qml
        qml/WorkersTab.qml
        qml/WorkerDetails.qml
        qml/LinkTicketDialog.qml
        qml/Main.qml
        qml/MainView.qml
        qml/ObsidianPane.qml
        qml/PrimaryButton.qml
        qml/RemoteText.qml
        qml/RulesTab.qml
        qml/SettingsPage.qml
        qml/SettingsPane.qml
        qml/Sidebar.qml qml/SidebarNav.qml qml/SidebarTools.qml qml/AgentList.qml qml/AgentRow.qml
        qml/SourcesPane.qml
        qml/Swatch.qml
        qml/SyDialog.qml
        qml/TerminalTab.qml qml/TerminalList.qml qml/TerminalPage.qml qml/TerminalDialogs.qml
        qml/UpdateBanner.qml
        qml/ClosableMessage.qml
        qml/ErrorBar.qml
)
target_link_libraries(switchyard_ui PUBLIC Qt6::Quick Qt6::QuickControls2)

# icon resource for the window when the theme has none
set(SY_ICON ${CMAKE_CURRENT_SOURCE_DIR}/../../../branding/switchyard-icon.svg)
set_source_files_properties(${SY_ICON} PROPERTIES QT_RESOURCE_ALIAS switchyard.svg)
qt_add_resources(switchyard_kde icons PREFIX /icons FILES ${SY_ICON})

add_executable(switchyard app/main.cpp)
target_compile_definitions(switchyard PRIVATE SWITCHYARD_VERSION="${PROJECT_VERSION}")
target_link_libraries(switchyard PRIVATE switchyard_kde switchyard_ui switchyard_uiplugin Qt6::QuickWidgets Qt6::QuickControls2 KF6::CoreAddons)

# ---- install (consumed by packaging/linux) ------------------------------------------------------
install(TARGETS switchyard RUNTIME DESTINATION ${KDE_INSTALL_BINDIR})
install(FILES ../data/com.rcsslabs.switchyard.desktop DESTINATION ${KDE_INSTALL_APPDIR})
install(FILES ../../../branding/switchyard-icon.svg DESTINATION ${KDE_INSTALL_ICONDIR}/hicolor/scalable/apps RENAME com.rcsslabs.switchyard.svg)
install(FILES ../data/switchyard.notifyrc DESTINATION ${KDE_INSTALL_KNOTIFYRCDIR})
install(FILES ../data/com.rcsslabs.switchyard.metainfo.xml DESTINATION ${KDE_INSTALL_METAINFODIR})

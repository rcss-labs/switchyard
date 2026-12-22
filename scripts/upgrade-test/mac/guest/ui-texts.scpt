-- ui-texts.scpt: prints the texts shown in the first window of the app "Switchyard", one per line
tell application "System Events"
  tell process "Switchyard"
    set out to ""
    repeat with e in (entire contents of window 1)
      try
        if role of e is "AXStaticText" then set out to out & (name of e as text) & linefeed
      end try
    end repeat
    return out
  end tell
end tell

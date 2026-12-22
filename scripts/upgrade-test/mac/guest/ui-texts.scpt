-- ui-texts.scpt: prints the texts shown in the first window of the app "Switchyard", one per line
-- (the list is taken first: looping over "entire contents of window 1" directly finds nothing)
tell application "System Events"
  tell process "Switchyard"
    set out to ""
    set els to entire contents of window 1
    repeat with e in els
      try
        if role of e is "AXStaticText" then set out to out & (name of e as text) & linefeed
      end try
    end repeat
    return out
  end tell
end tell

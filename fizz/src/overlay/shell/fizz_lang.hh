// Tonic: the menu in the language picked in the launcher. The text is changed
// where it is measured and drawn, so the menu's own code stays as VKIntox has it.
#pragma once

#include <string>

// The text about to be drawn or measured, or the same text if there is nothing
// to say it with. `end` may be null.
void fizz_tr(const char*& begin, const char*& end);

namespace fizz_lang
{
    // Takes a table of "english<TAB>translation" lines.
    void use(const char* table);
    // The code in the launcher's file, or "" for English.
    const std::string& code();
    // A Windows font with the characters the text font lacks, or null.
    const char* font_file();
} // namespace fizz_lang

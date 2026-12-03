"""colors explain's History reading: plays in play order from the HISTORY playlist (docs/notes/bugs.md)."""
from __future__ import annotations

import xml.etree.ElementTree as ET

from dj_track_analyzer import colors

# The history's COLLECTION lists each track once, in an order of its own; the plays and their times are the
# HISTORY playlist's entries. Out of order on purpose; a preview (PLAYEDPUBLIC="0"); b.mp3 twice back to back;
# a KEY the history's collection lacks (z.mp3: its colour from the KEY); one without STARTTIME, one with a bad date.
HISTORY = """<NML VERSION="19"><COLLECTION ENTRIES="4">
<ENTRY TITLE="D"><LOCATION DIR="/:m/:" FILE="d.mp3" VOLUME="HD"></LOCATION></ENTRY>
<ENTRY TITLE="C"><LOCATION DIR="/:m/:" FILE="c.mp3" VOLUME="HD"></LOCATION></ENTRY>
<ENTRY TITLE="B"><LOCATION DIR="/:m/:" FILE="b.mp3" VOLUME="HD"></LOCATION></ENTRY>
<ENTRY TITLE="A"><LOCATION DIR="/:m/:" FILE="a.mp3" VOLUME="HD"></LOCATION></ENTRY>
</COLLECTION><PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1"><NODE TYPE="PLAYLIST" NAME="HISTORY">
<PLAYLIST ENTRIES="9" TYPE="PROTOCOL">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:c.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="300"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:a.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="100"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:d.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="150" PLAYEDPUBLIC="0"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:b.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="200" PLAYEDPUBLIC="1"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:b.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="250"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:z.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778778" STARTTIME="10"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:d.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:d.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="x" STARTTIME="5"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:d.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="400"></EXTENDEDDATA></ENTRY>
</PLAYLIST></NODE></SUBNODES></NODE></PLAYLISTS></NML>"""

COLOURS = {"a.mp3": 1, "b.mp3": 2, "c.mp3": 3, "d.mp3": 4, "z.mp3": 7}


def test_history_plays_in_play_order():
    got = colors._history_colours(ET.fromstring(HISTORY), lambda loc: COLOURS.get(loc.get("FILE")))
    # a, b (once), c, d, z by their start; the preview and the entries without a good time left out
    assert got == [1, 2, 3, 4, 7]

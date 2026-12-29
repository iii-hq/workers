"""The iii mark check (.github/scripts/iii_mark.py): its own cases, and the drifts it must catch."""

import importlib.util
from pathlib import Path

_SPEC = importlib.util.spec_from_file_location("iii_mark", Path(__file__).parents[1] / "iii_mark.py")
iii_mark = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(iii_mark)


def problems(text: str) -> list[str]:
    return iii_mark.problems_with(iii_mark.rects_in(text))[0]


def test_self_test_passes():
    iii_mark.self_test()


def test_the_designer_file_and_the_favicon_are_the_mark():
    designer = (Path(__file__).parents[3] / "ade/web/src/icons/iii-ink.svg").read_text()
    assert iii_mark.problems_with(iii_mark.rects_in(designer)) == ([], True)
    assert problems(iii_mark.favicon_svg()) == []


def test_the_iii_dev_drift_is_caught():
    drift = (
        '<svg viewBox="0 0 933.61 1050.31"><rect width="233.4" height="233.4"/>'
        '<rect y="350.1" width="233.4" height="700.21"/><rect x="350.1" width="233.4" height="233.4"/>'
        '<rect x="350.1" y="350.1" width="233.4" height="700.21"/><rect x="700.21" width="233.4" height="233.4"/>'
        '<rect x="700.21" y="350.1" width="233.4" height="700.21"/></svg>'
    )
    assert any("stem height 3.000" in p for p in problems(drift))
    assert iii_mark.LEGACY.search(drift)


def test_columns_too_far_apart_are_caught():
    wide = "".join(
        f'<rect x="{x}" y="{y}" width="4" height="{h}"/>' for x in (1, 8, 15) for y, h in ((0, 4), (6, 10))
    )
    assert any("gap between columns 0.750" in p for p in problems(wide))


def test_the_favicon_is_black_on_white_with_three_of_fourteen_around():
    rows = iii_mark.favicon_pixels(14, "tile")  # the favicon's square, without its rounded corners
    assert rows[0] == bytes((255, 255, 255, 255)) * 14
    assert rows[3][3 * 4 : 5 * 4] == bytes((0, 0, 0, 255)) * 2
    assert rows[5][3 * 4] == 255  # the gap under the dot
    assert rows[10][9 * 4 : 11 * 4] == bytes((0, 0, 0, 255)) * 2
    assert rows[11] == bytes((255, 255, 255, 255)) * 14


def test_the_favicon_has_rounded_corners_and_the_tile_square_ones():
    favicon, tile = iii_mark.favicon_pixels(28), iii_mark.favicon_pixels(28, "tile")
    alpha = lambda rows, x, y: rows[y][x * 4 + 3]  # noqa: E731
    assert alpha(favicon, 0, 0) == alpha(favicon, 27, 27) == 0  # clear outside the curve
    assert alpha(favicon, 14, 0) == alpha(favicon, 0, 14) == 255  # the edges, between the corners
    assert all(alpha(tile, x, y) == 255 for x in range(28) for y in range(28))  # iOS rounds it itself
    assert favicon[6:22] == tile[6:22]  # the mark and the rows beside it are the same
    assert ' rx="3"' in iii_mark.favicon_svg() and " rx=" not in iii_mark.favicon_svg("tile")


def test_a_stage_icon_is_the_same_mark_in_white_on_the_stage_art():
    stages = sorted(path.stem for path in iii_mark.STAGE_ART.glob("*.svg"))
    assert stages == ["blueprint", "night", "sunrise"]
    for stage in stages:
        icon = iii_mark.favicon_svg(stage=stage)
        assert problems(icon) == []
        assert icon.count('fill="#fff"/>') == 6 and '<rect width="14" height="14" rx="3"/>' in icon

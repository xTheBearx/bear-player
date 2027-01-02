"""Format graphics-card diagnostics without running any device checks."""

from math import isfinite


def complete(result):
    """Check both the timed run and the separate comparison with seeks."""
    pictures = result.get("pictures", 0)
    compared = result.get("compared", 0)
    device = result.get("device")
    return (
        pictures > 1
        and compared >= pictures
        and bool(device)
        and result.get("timed_device", device) == device
        and result.get("decoded_by_card") == pictures - 1
        and result.get("compared_from_card") == compared - 1
    )


def rate(result, side):
    elapsed = result.get(side)
    if result.get("error") or not elapsed:
        return None
    if not isfinite(elapsed) or elapsed <= 0:
        return None
    if side == "card_ms" and not complete(result):
        return None
    return 1000 * (result["pictures"] - 1) / elapsed


def speed(result, side):
    value = rate(result, side)
    return "" if value is None else f"{value:.0f}"


def table(head, rows):
    lines = ["| " + " | ".join(head) + " |", "|" + "---|" * len(head)]
    return "\n".join(
        lines
        + [
            "| " + " | ".join(str(v).replace("|", "/") for v in r) + " |"
            for r in rows
        ]
    )


def _renderer_rows(r, parts):
    parts.append("## Colours in a window")
    rows = []
    for c in r["colours"]:
        verdict = "passed" if c["passed"] else "FAILED"
        if not c["counts"]:
            verdict = f"not available, SDL took {c['used']}: {verdict}"
        rows.append(
            (
                c["renderer"],
                c["colours"] or "",
                c.get("largest difference", ""),
                verdict,
            )
        )
    parts.append(
        table(["Renderer", "Converts", "Largest difference", "Result"], rows)
    )


def _video_rows(d):
    rows = [
        (
            v["file"],
            v["verdict"],
            f"{v.get('compared_from_card', '')}/{v.get('compared', '')}",
            v.get("differing", ""),
            v.get("largest_difference", ""),
            speed(v, "card_ms"),
            speed(v, "processor_ms"),
            v.get("error", ""),
        )
        for v in d["videos"]
    ]
    return rows


def _decode_rows(r, parts):
    parts.append("## Decoding")
    if not r["decoding"]:
        parts.append("No card that can decode was found.")
    for d in r["decoding"]:
        parts.append(f"### {d['device']}")
        rows = _video_rows(d)
        parts.append(
            table(
                [
                    "Video",
                    "Result",
                    "From the card",
                    "Differing",
                    "Largest difference",
                    "Card, pictures/s",
                    "Processor, pictures/s",
                    "Error",
                ],
                rows,
            )
        )


def report(r):
    parts = [
        f"# Graphics card test, {r['date']}",
        f"Commit {r['commit']}{' with changes' if r['changed'] else ''}",
    ]
    parts.append(
        "\n".join(
            f"- {k}: {'; '.join(v) if isinstance(v, list) else v}"
            for k, v in r["system"].items()
        )
    )
    _renderer_rows(r, parts)
    _decode_rows(r, parts)
    return "\n\n".join(parts) + "\n"

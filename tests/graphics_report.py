"""Format graphics-card diagnostics without running any device checks."""


def speed(result, side):
    return (
        f"{1000 * (result['pictures'] - 1) / max(result[side], 1):.0f}"
        if side in result
        else ""
    )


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

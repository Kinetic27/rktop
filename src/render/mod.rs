use std::collections::BTreeMap;

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};

use crate::{
    app::{AppState, DiskSnapshot, GpuSnapshot, HostSnapshot, Mode},
    theme,
};

const MAX_DISK_MOUNT_LABEL_WIDTH: usize = 12;
const MIN_TERMINAL_WIDTH: u16 = 40;
const MIN_TERMINAL_HEIGHT: u16 = 24;
const CARD_BORDER_ROWS: u16 = 2;
const CARD_FIXED_CONTENT_ROWS: usize = 7;
const MAX_DISK_ROWS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TerminalSizeRequirement {
    width: u16,
    height: u16,
}

pub struct Dashboard<'a> {
    pub state: &'a AppState,
}

pub fn draw(frame: &mut Frame<'_>, dashboard: &Dashboard<'_>) {
    let area = frame.area();
    let root = Block::new().style(Style::default().bg(theme::BG).fg(theme::TEXT));
    frame.render_widget(root, area);

    let requirement = minimum_terminal_size();
    if area.width < requirement.width || area.height < requirement.height {
        draw_terminal_too_small(frame, area, requirement);
        return;
    }

    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(18)])
        .margin(1)
        .split(area);

    draw_header(frame, vertical[0], dashboard.state);
    draw_host_grid(frame, vertical[1], dashboard.state);
}

fn minimum_terminal_size() -> TerminalSizeRequirement {
    TerminalSizeRequirement {
        width: MIN_TERMINAL_WIDTH,
        height: MIN_TERMINAL_HEIGHT,
    }
}

fn draw_terminal_too_small(
    frame: &mut Frame<'_>,
    area: Rect,
    requirement: TerminalSizeRequirement,
) {
    let width_ok = area.width >= requirement.width;
    let height_ok = area.height >= requirement.height;
    let width_style = Style::default().fg(if width_ok {
        ratatui::style::Color::Green
    } else {
        ratatui::style::Color::Red
    });
    let height_style = Style::default().fg(if height_ok {
        ratatui::style::Color::Green
    } else {
        ratatui::style::Color::Red
    });

    let message = vec![
        Line::from(Span::styled(
            "Terminal size too small:",
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::raw("Width = "),
            Span::styled(area.width.to_string(), width_style),
            Span::raw(" Height = "),
            Span::styled(area.height.to_string(), height_style),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "Needed for current config:",
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(format!(
            "Width = {} Height = {}",
            requirement.width, requirement.height
        )),
        Line::from(""),
        Line::from(Span::styled(
            "q / ctrl-c / esc exits",
            Style::default().fg(theme::MUTED),
        )),
    ];

    let popup = centered_rect(
        area,
        area.width.min(40),
        area.height.min(message.len() as u16),
    );
    frame.render_widget(
        Paragraph::new(message)
            .style(Style::default().bg(theme::BG).fg(theme::TEXT))
            .alignment(Alignment::Left),
        popup,
    );
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    Rect::new(x, y, width.min(area.width), height.min(area.height))
}

fn draw_header(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    let summary = Line::from(vec![
        Span::styled("▣ ", Style::default().fg(theme::ACCENT)),
        Span::styled(
            &state.title,
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            header_detail_text(state.hosts.len(), state.refresh_interval_ms),
            Style::default().fg(theme::MUTED),
        ),
    ]);

    frame.render_widget(
        Paragraph::new(vec![summary])
            .block(panel_block(" Overview "))
            .alignment(Alignment::Left),
        area,
    );
}

fn header_detail_text(host_count: usize, refresh_interval_ms: u64) -> String {
    format!(
        "{} hosts · refresh {} · +/- 100ms · q/ctrl-c/esc exits",
        host_count,
        format_refresh_ms(refresh_interval_ms)
    )
}

fn draw_host_grid(frame: &mut Frame<'_>, area: Rect, state: &AppState) {
    if state.hosts.is_empty() {
        frame.render_widget(
            Paragraph::new("No enabled hosts configured").block(panel_block(" Hosts ")),
            area,
        );
        return;
    }

    let block = panel_block(" Hosts ");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let columns = grid_columns(inner.width, state.hosts.len());
    let row_infos = row_layout_infos(&state.hosts, columns, inner.width);
    let column_disk_mount_widths = column_disk_mount_widths(&state.hosts, columns);
    let rows = disk_priority_row_areas(inner, &row_infos);

    for (row_info, row_area) in row_infos.iter().zip(rows.iter()) {
        let row_hosts = &state.hosts[row_info.start..row_info.end];
        let cols = host_column_areas(*row_area, row_hosts.len());

        for (col_index, (host, col)) in row_hosts.iter().zip(cols.iter()).enumerate() {
            let layout = card_content_layout(
                col.height.saturating_sub(CARD_BORDER_ROWS),
                row_info.disk_rows,
                row_info.gpu_rows,
            );
            let mount_width = column_disk_mount_widths
                .get(col_index)
                .copied()
                .unwrap_or(1);
            draw_host_card(frame, *col, host, layout, mount_width);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowLayoutInfo {
    start: usize,
    end: usize,
    disk_rows: usize,
    gpu_rows: usize,
}

fn host_column_areas(area: Rect, host_count: usize) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints(vec![Constraint::Ratio(1, host_count as u32); host_count])
        .split(area)
}

fn row_layout_infos(hosts: &[HostSnapshot], columns: usize, width: u16) -> Vec<RowLayoutInfo> {
    hosts
        .chunks(columns)
        .enumerate()
        .map(|(row_index, row_hosts)| {
            let start = row_index * columns;
            let end = start + row_hosts.len();
            let disk_rows = row_hosts
                .iter()
                .filter(|host| host.status.badge() != "UNAVAILABLE")
                .map(|host| host.disks.len().min(MAX_DISK_ROWS))
                .max()
                .unwrap_or(0);
            RowLayoutInfo {
                start,
                end,
                disk_rows,
                gpu_rows: row_hosts
                    .iter()
                    .zip(host_column_areas(Rect::new(0, 0, width, 1), row_hosts.len()).iter())
                    .map(|(host, area)| {
                        host.gpus
                            .len()
                            .div_ceil(gpu_columns(&host.gpus, area.width.saturating_sub(2)))
                    })
                    .max()
                    .unwrap_or(0),
            }
        })
        .collect()
}

fn column_disk_mount_widths(hosts: &[HostSnapshot], columns: usize) -> Vec<usize> {
    let mut widths = vec![1; columns.max(1)];
    for (index, host) in hosts.iter().enumerate() {
        if host.status.badge() == "UNAVAILABLE" {
            continue;
        }
        let column = index % columns.max(1);
        for disk in host.disks.iter().take(MAX_DISK_ROWS) {
            widths[column] = widths[column]
                .max(short_mount(&disk.mount).chars().count())
                .min(MAX_DISK_MOUNT_LABEL_WIDTH);
        }
    }
    widths
}

fn disk_priority_row_areas(area: Rect, row_infos: &[RowLayoutInfo]) -> Vec<Rect> {
    let heights = disk_priority_row_heights(area.height, row_infos);
    let mut y = area.y;
    heights
        .into_iter()
        .map(|height| {
            let rect = Rect::new(area.x, y, area.width, height);
            y = y.saturating_add(height);
            rect
        })
        .collect()
}

fn disk_priority_row_heights(total_height: u16, row_infos: &[RowLayoutInfo]) -> Vec<u16> {
    if row_infos.is_empty() {
        return Vec::new();
    }

    let mut heights = row_infos
        .iter()
        .map(|row| preferred_row_height(row.disk_rows, row.gpu_rows))
        .collect::<Vec<_>>();
    let preferred_total = heights.iter().sum::<u16>();

    if preferred_total < total_height {
        distribute_extra_height(&mut heights, total_height - preferred_total);
    } else if preferred_total > total_height {
        shrink_row_heights(&mut heights, preferred_total - total_height);
    }

    let used = heights.iter().sum::<u16>();
    if let Some(last) = heights.last_mut() {
        *last = last.saturating_add(total_height.saturating_sub(used));
    }
    heights
}

fn preferred_row_height(disk_rows: usize, gpu_rows: usize) -> u16 {
    (usize::from(CARD_BORDER_ROWS)
        + CARD_FIXED_CONTENT_ROWS
        + gpu_rows * 2
        + disk_rows.min(MAX_DISK_ROWS))
    .min(usize::from(u16::MAX)) as u16
}

fn distribute_extra_height(heights: &mut [u16], mut extra: u16) {
    let mut index = 0usize;
    while extra > 0 && !heights.is_empty() {
        heights[index] = heights[index].saturating_add(1);
        extra -= 1;
        index = (index + 1) % heights.len();
    }
}

fn shrink_row_heights(heights: &mut [u16], mut excess: u16) {
    while excess > 0 {
        let Some((index, _)) = heights
            .iter()
            .enumerate()
            .filter(|(_, height)| **height > 0)
            .max_by_key(|(_, height)| **height)
        else {
            break;
        };
        heights[index] -= 1;
        excess -= 1;
    }
}

fn grid_columns(width: u16, host_count: usize) -> usize {
    let columns = if width >= 180 {
        3
    } else if width >= 88 {
        2
    } else {
        1
    };
    columns.min(host_count.max(1))
}

fn draw_host_card(
    frame: &mut Frame<'_>,
    area: Rect,
    host: &HostSnapshot,
    layout: CardContentLayout,
    disk_mount_width: usize,
) {
    let block = Block::default()
        .title(format!(" {} {} ", host.name, host.status.badge()))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(host.status.color()))
        .style(Style::default().bg(theme::PANEL).fg(theme::TEXT));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut lines = vec![
        Line::from(vec![Span::styled(
            &host.role,
            Style::default()
                .fg(theme::TEXT)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(vec![
            Span::raw(host.hostname.as_deref().unwrap_or("-")),
            Span::styled(" · ", Style::default().fg(theme::MUTED)),
            Span::raw(short_kernel(host.kernel.as_deref())),
            Span::styled(" · ", Style::default().fg(theme::MUTED)),
            Span::raw(format_uptime(host.uptime_seconds)),
        ]),
    ];
    let available = host.status.badge() != "UNAVAILABLE";
    let history_width = history_graph_width(inner.width);
    lines.push(cpu_section_line(host, inner.width));
    if available {
        lines.extend(history_graph_lines(
            &host.cpu_history,
            theme::CPU,
            layout.cpu_graph_rows,
            history_width,
        ));
    } else {
        lines.extend(blank_lines(layout.cpu_graph_rows));
    }

    lines.push(section_line(
        "ram",
        &ram_detail(host),
        theme::RAM,
        inner.width,
    ));
    if available {
        lines.extend(history_graph_lines(
            &host.ram_history,
            theme::RAM,
            layout.ram_graph_rows,
            history_width,
        ));
    } else {
        lines.extend(blank_lines(layout.ram_graph_rows));
    }

    let gpu_columns = gpu_columns(&host.gpus, inner.width);
    let mut rendered_gpu_rows = 0;
    for (row, gpus) in host.gpus.chunks(gpu_columns).enumerate() {
        lines.extend(gpu_row_lines(
            gpus,
            row * gpu_columns,
            layout.gpu_graph_rows[row],
            inner.width,
            available,
        ));
        rendered_gpu_rows += 1;
    }
    for graph_rows in layout.gpu_graph_rows.iter().skip(rendered_gpu_rows) {
        lines.extend(blank_lines(2 + graph_rows));
    }

    lines.push(net_line(host, inner.width));
    let net_upper = network_graph_upper(&host.net_history);
    lines.push(Line::from(Span::styled(
        match net_upper {
            Some(upper) => format!("RX+TX max {}", format_rate(Some(upper))),
            None => "RX+TX max N/A (sampling)".to_string(),
        },
        Style::default().fg(theme::MUTED),
    )));
    if available {
        lines.extend(throughput_graph_lines(
            &host.net_history,
            layout.net_graph_rows,
            history_width,
            net_upper.unwrap_or(1.0),
        ));
    } else {
        lines.extend(blank_lines(layout.net_graph_rows));
    }

    if !available || host.disks.is_empty() {
        lines.push(disk_no_data_line(inner.width));
        lines.extend(blank_lines(layout.disk_rows));
    } else {
        lines.push(disk_section_line(host, inner.width));
        let rendered_disk_rows = host.disks.len().min(layout.disk_rows);
        lines.extend(disk_lines(
            &host.disks,
            layout.disk_rows,
            inner.width,
            disk_mount_width,
        ));
        lines.extend(blank_lines(
            layout.disk_rows.saturating_sub(rendered_disk_rows),
        ));
    }

    frame.render_widget(
        Paragraph::new(lines).style(Style::default().fg(theme::TEXT)),
        inner,
    );
}

fn section_line(
    label: &str,
    parts: &[String],
    color: ratatui::style::Color,
    inner_width: u16,
) -> Line<'static> {
    let parts = parts
        .iter()
        .map(|part| SectionDetail::new(part.clone(), theme::TEXT))
        .collect::<Vec<_>>();
    section_line_with_details(label, &parts, color, inner_width)
}

#[derive(Debug, Clone)]
struct SectionDetail {
    text: String,
    color: ratatui::style::Color,
}

impl SectionDetail {
    fn new(text: String, color: ratatui::style::Color) -> Self {
        Self { text, color }
    }
}

fn section_line_with_details(
    label: &str,
    parts: &[SectionDetail],
    color: ratatui::style::Color,
    inner_width: u16,
) -> Line<'static> {
    let title = label.to_string();
    let prefix_len = 1 + Span::raw(title.as_str()).width();
    let separator_len = parts.len();
    let detail_len = parts
        .iter()
        .map(|part| Span::raw(part.text.as_str()).width())
        .sum::<usize>()
        + separator_len;
    let rule_len = usize::from(inner_width)
        .saturating_sub(prefix_len + detail_len)
        .max(1);

    let mut spans = vec![
        Span::styled("─", Style::default().fg(theme::BORDER)),
        Span::styled(
            title,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled("─".repeat(rule_len), Style::default().fg(theme::BORDER)),
    ];

    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::styled("─", Style::default().fg(theme::BORDER)));
        }
        spans.push(Span::styled(
            part.text.clone(),
            Style::default().fg(part.color),
        ));
    }
    spans.push(Span::styled("─", Style::default().fg(theme::BORDER)));

    Line::from(spans)
}

fn cpu_section_line(host: &HostSnapshot, inner_width: u16) -> Line<'static> {
    let details = cpu_detail_styled(host);
    section_line_with_details("cpu", &details, theme::CPU, inner_width)
}

fn gpu_detail(gpu: &GpuSnapshot) -> Vec<String> {
    let metrics = &gpu.metrics;
    let memory = |value: Option<u64>| {
        value
            .map(|bytes| format!("{:.1}G", bytes as f64 / 1_073_741_824.0))
            .unwrap_or_else(|| "N/A".to_string())
    };
    vec![
        metrics
            .usage_percent
            .map(|percent| format!("{percent:.0}%"))
            .unwrap_or_else(|| "N/A".to_string()),
        format!(
            "{}/{}",
            memory(metrics.memory_used_bytes),
            memory(metrics.memory_total_bytes)
        ),
        metrics
            .temperature_celsius
            .map(|temp| format!("{temp:.0}°C"))
            .unwrap_or_else(|| "N/A".to_string()),
    ]
}

fn gpu_columns(gpus: &[GpuSnapshot], width: u16) -> usize {
    let minimum = gpus
        .iter()
        .map(|gpu| Line::from(gpu_detail(gpu).join(" · ")).width())
        .max()
        .unwrap_or(0)
        .max(34);
    if gpus.len() > 1 && usize::from(width) >= minimum * 2 + 1 {
        2
    } else {
        1
    }
}

fn compact_gpu_name(name: &str) -> &str {
    let short = name
        .strip_prefix("NVIDIA ")
        .or_else(|| name.strip_prefix("Advanced Micro Devices, Inc. [AMD/ATI] "))
        .or_else(|| name.strip_prefix("Intel Corporation "))
        .unwrap_or(name);
    let short = short.strip_suffix(" Workstation Edition").unwrap_or(short);
    let short = short.strip_suffix(" Max-Q").unwrap_or(short);
    short.strip_suffix(" Blackwell").unwrap_or(short)
}

fn gpu_name_to_width(name: &str, width: usize) -> String {
    let span = Span::raw(name);
    if span.width() <= width {
        return name.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut text = String::new();
    let mut used = 0;
    for grapheme in span.styled_graphemes(Style::default()) {
        let next = Span::raw(grapheme.symbol).width();
        if used + next > width - 1 {
            break;
        }
        text.push_str(grapheme.symbol);
        used += next;
    }
    text.push('…');
    text
}

fn gpu_cell_lines(
    gpu: &GpuSnapshot,
    index: usize,
    graph_rows: usize,
    width: u16,
    available: bool,
) -> Vec<Line<'static>> {
    let label = format!("gpu {index}");
    let name_width = usize::from(width).saturating_sub(label.len() + 3);
    let name = gpu_name_to_width(compact_gpu_name(&gpu.metrics.name), name_width);
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                label,
                Style::default().fg(theme::GPU).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" · {name}"), Style::default().fg(theme::MUTED)),
        ]),
        Line::from(gpu_detail(gpu).join(" · ")),
    ];
    if available && gpu.metrics.usage_percent.is_some() {
        lines.extend(history_graph_lines(
            &gpu.history,
            theme::GPU,
            graph_rows,
            usize::from(width),
        ));
    } else {
        lines.extend(blank_lines(graph_rows));
    }
    lines
}

fn gpu_row_lines(
    gpus: &[GpuSnapshot],
    first_index: usize,
    graph_rows: usize,
    width: u16,
    available: bool,
) -> Vec<Line<'static>> {
    if gpus.len() == 1 {
        return gpu_cell_lines(&gpus[0], first_index, graph_rows, width, available);
    }
    let left_width = width.saturating_sub(1) / 2;
    let right_width = width.saturating_sub(left_width + 1);
    let left = gpu_cell_lines(&gpus[0], first_index, graph_rows, left_width, available);
    let right = gpu_cell_lines(
        &gpus[1],
        first_index + 1,
        graph_rows,
        right_width,
        available,
    );
    left.into_iter()
        .zip(right)
        .map(|(mut left, right)| {
            let padding = usize::from(left_width).saturating_sub(left.width());
            left.spans.push(Span::raw(" ".repeat(padding)));
            left.spans
                .push(Span::styled("│", Style::default().fg(theme::BORDER)));
            left.spans.extend(right.spans);
            left
        })
        .collect()
}

fn history_graph_lines(
    history: &[u16],
    color: ratatui::style::Color,
    rows: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let points = history
        .iter()
        .map(|&value| f64::from(value))
        .collect::<Vec<_>>();
    vertical_braille_graph(&points, rows, width, 100.0)
        .into_iter()
        .map(|graph| graph_line(&graph, color))
        .collect::<Vec<_>>()
}

fn network_graph_upper(history: &[f64]) -> Option<f64> {
    history
        .iter()
        .copied()
        .reduce(f64::max)
        .map(|peak| peak.max(1.0))
}

fn throughput_graph_lines(
    history: &[f64],
    rows: usize,
    width: usize,
    upper: f64,
) -> Vec<Line<'static>> {
    vertical_braille_graph(history, rows, width, upper)
        .into_iter()
        .map(|graph| graph_line(&graph, theme::NETWORK))
        .collect()
}

fn blank_lines(count: usize) -> Vec<Line<'static>> {
    std::iter::repeat_with(|| Line::from(""))
        .take(count)
        .collect()
}

#[derive(Debug, Clone)]
struct CardContentLayout {
    cpu_graph_rows: usize,
    ram_graph_rows: usize,
    net_graph_rows: usize,
    gpu_graph_rows: Vec<usize>,
    disk_rows: usize,
}

fn card_content_layout(
    inner_height: u16,
    row_disk_count: usize,
    gpu_rows: usize,
) -> CardContentLayout {
    let height = usize::from(inner_height);
    let fixed_rows = CARD_FIXED_CONTENT_ROWS + gpu_rows * 2;
    let disk_rows = row_disk_count
        .min(MAX_DISK_ROWS)
        .min(height.saturating_sub(fixed_rows));
    let graph_rows = height.saturating_sub(fixed_rows + disk_rows);

    let graph_count = 3 + gpu_rows;
    let base_graph_rows = graph_rows / graph_count;
    let extra_graph_rows = graph_rows % graph_count;
    let cpu_graph_rows = base_graph_rows + usize::from(extra_graph_rows > 0);
    let ram_graph_rows = base_graph_rows + usize::from(extra_graph_rows > 1);
    // Keep utilization graphs visible before spending spare rows on throughput.
    let net_graph_rows = base_graph_rows + usize::from(extra_graph_rows > 2 + gpu_rows);

    CardContentLayout {
        cpu_graph_rows,
        ram_graph_rows,
        net_graph_rows,
        gpu_graph_rows: (0..gpu_rows)
            .map(|i| base_graph_rows + usize::from(extra_graph_rows > i + 2))
            .collect(),
        disk_rows,
    }
}

fn history_graph_width(inner_width: u16) -> usize {
    usize::from(inner_width).max(18)
}

#[derive(Debug, Clone, Copy)]
struct GraphCell {
    glyph: char,
    active: bool,
}

fn graph_line(cells: &[GraphCell], color: ratatui::style::Color) -> Line<'static> {
    let mut spans = Vec::new();
    let mut current_active = None;
    let mut text = String::new();

    for cell in cells {
        if current_active.is_some_and(|active| active != cell.active) {
            push_graph_span(&mut spans, std::mem::take(&mut text), current_active, color);
        }
        current_active = Some(cell.active);
        text.push(cell.glyph);
    }
    push_graph_span(&mut spans, text, current_active, color);

    Line::from(spans)
}

fn push_graph_span(
    spans: &mut Vec<Span<'static>>,
    text: String,
    active: Option<bool>,
    color: ratatui::style::Color,
) {
    if text.is_empty() {
        return;
    }
    let graph_color = if active.unwrap_or(false) {
        color
    } else {
        theme::BORDER
    };
    spans.push(Span::styled(text, Style::default().fg(graph_color)));
}

fn vertical_braille_graph(
    history: &[f64],
    rows: usize,
    width: usize,
    upper: f64,
) -> Vec<Vec<GraphCell>> {
    const LEFT_DOTS: [u8; 4] = [0x40, 0x04, 0x02, 0x01];
    const RIGHT_DOTS: [u8; 4] = [0x80, 0x20, 0x10, 0x08];

    if rows == 0 || width == 0 {
        return Vec::new();
    }

    let total_pixels = rows * 4;
    let max_points = width * 2;
    let points = resampled_history_points(history, max_points);
    let mut masks = vec![vec![0u8; width]; rows];

    for (idx, value) in points.iter().enumerate() {
        if !value.is_finite() || *value <= 0.0 {
            continue;
        }
        let x = idx / 2;
        if x >= width {
            continue;
        }
        let filled_pixels =
            ((*value / upper).clamp(0.0, 1.0) * total_pixels as f64).ceil() as usize;
        let dots = if idx % 2 == 0 { LEFT_DOTS } else { RIGHT_DOTS };
        for filled_y in 0..filled_pixels {
            let row = rows - 1 - (filled_y / 4);
            let sub_row = filled_y % 4;
            masks[row][x] |= dots[sub_row];
        }
    }

    masks
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|mask| {
                    let glyph = if mask == 0 {
                        ' '
                    } else {
                        char::from_u32(0x2800 + u32::from(mask)).unwrap_or(' ')
                    };
                    GraphCell {
                        glyph,
                        active: mask != 0,
                    }
                })
                .collect()
        })
        .collect()
}

fn resampled_history_points<T: Copy>(source: &[T], target_len: usize) -> Vec<T> {
    if target_len == 0 || source.is_empty() {
        return Vec::new();
    }
    if source.len() == 1 {
        return vec![source[0]; target_len];
    }

    let last = source.len() - 1;
    let target_last = target_len.saturating_sub(1).max(1);
    (0..target_len)
        .map(|idx| {
            let source_idx = (idx * last + target_last / 2) / target_last;
            source[source_idx]
        })
        .collect()
}

fn progress_bar(percent: u16, width: usize) -> String {
    let filled = ((usize::from(percent.min(100)) * width) + 50) / 100;
    let mut bar = String::with_capacity(width + 2);
    bar.push('▕');
    bar.extend(std::iter::repeat_n('█', filled));
    bar.extend(std::iter::repeat_n('░', width.saturating_sub(filled)));
    bar.push('▏');
    bar
}

fn load_text(host: &HostSnapshot) -> String {
    match (host.load_1m, host.load_5m, host.load_15m) {
        (Some(a), Some(b), Some(c)) => format!("{a:.2} {b:.2} {c:.2}"),
        (Some(a), _, _) => format!("{a:.2}"),
        _ => "-".to_string(),
    }
}

#[cfg(test)]
fn cpu_detail(host: &HostSnapshot) -> Vec<String> {
    cpu_detail_styled(host)
        .into_iter()
        .map(|detail| detail.text)
        .collect()
}

fn cpu_detail_styled(host: &HostSnapshot) -> Vec<SectionDetail> {
    if host.load_1m.is_none() && host.cpu_cores.is_none() && host.cpu_temperature_celsius.is_none()
    {
        return vec![SectionDetail::new("no data".to_string(), theme::TEXT)];
    }

    let mut parts = Vec::new();
    if let Some(temp) = host.cpu_temperature_celsius {
        parts.push(SectionDetail::new(
            temperature_text(Some(temp)),
            temperature_color(temp),
        ));
    }
    parts.push(SectionDetail::new(
        format!("{}%", host.cpu_percent),
        theme::TEXT,
    ));
    parts
}

fn temperature_text(temperature_celsius: Option<f32>) -> String {
    temperature_celsius
        .map(|temp| format!("{temp:.1}°C"))
        .unwrap_or_else(|| "-".to_string())
}

fn temperature_color(temperature_celsius: f32) -> ratatui::style::Color {
    if temperature_celsius >= 85.0 {
        ratatui::style::Color::Red
    } else if temperature_celsius >= 70.0 {
        ratatui::style::Color::Yellow
    } else {
        theme::TEXT
    }
}

fn ram_detail(host: &HostSnapshot) -> Vec<String> {
    if host.ram_used_kib.is_none() && host.ram_total_kib.is_none() {
        return vec!["no data".to_string()];
    }

    vec![
        size_pair_text(host.ram_used_kib, host.ram_total_kib),
        format!("{}%", host.ram_percent),
    ]
}

fn format_uptime(seconds: Option<u64>) -> String {
    let Some(seconds) = seconds else {
        return "up -".to_string();
    };
    let total_minutes = seconds / 60;
    let days = total_minutes / (24 * 60);
    let hours = (total_minutes / 60) % 24;
    let minutes = total_minutes % 60;
    if days > 0 {
        format!("up {days}d {hours}:{minutes:02}")
    } else {
        format!("up {hours}:{minutes:02}")
    }
}

fn short_kernel(kernel: Option<&str>) -> String {
    kernel
        .map(|value| {
            value
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "-".to_string())
}

fn kib_pair(used: Option<u64>, total: Option<u64>) -> String {
    match (used, total) {
        (Some(used), Some(total)) => format!("{} / {}", kib_to_gib(used), kib_to_gib(total)),
        _ => "-".to_string(),
    }
}

fn kib_to_gib(kib: u64) -> String {
    format!("{:.1}GiB", kib as f64 / 1_048_576.0)
}

fn size_pair_text(used: Option<u64>, total: Option<u64>) -> String {
    format!("{}/{}", compact_size_text(used), compact_size_text(total))
}

fn compact_size_text(kib: Option<u64>) -> String {
    kib.map(kib_to_compact).unwrap_or_else(|| "-".to_string())
}

fn disk_section_line(host: &HostSnapshot, inner_width: u16) -> Line<'static> {
    section_line(
        "disk",
        &[format!("{}%", host.storage_percent)],
        theme::STORAGE,
        inner_width,
    )
}

fn disk_no_data_line(inner_width: u16) -> Line<'static> {
    section_line(
        "disk",
        &["no data".to_string()],
        theme::STORAGE,
        inner_width,
    )
}

fn net_line(host: &HostSnapshot, inner_width: u16) -> Line<'static> {
    section_line(
        "net",
        &[
            format!("↓{}", format_rate(host.net_rx_bytes_per_sec)),
            format!("↑{}", format_rate(host.net_tx_bytes_per_sec)),
        ],
        theme::NETWORK,
        inner_width,
    )
}

fn disk_lines(
    disks: &[DiskSnapshot],
    max_lines: usize,
    inner_width: u16,
    mount_width: usize,
) -> Vec<Line<'static>> {
    let detail_widths = disk_detail_widths(disks, max_lines);
    disks
        .iter()
        .take(max_lines)
        .map(|disk| disk_mount_line(disk, inner_width, mount_width, detail_widths))
        .collect()
}

fn disk_mount_line(
    disk: &DiskSnapshot,
    inner_width: u16,
    mount_width: usize,
    detail_widths: DiskDetailWidths,
) -> Line<'static> {
    let detail = disk_detail_text(
        disk.percent,
        Some(disk.used_kib),
        Some(disk.total_kib),
        detail_widths,
    );
    let detail_width = detail.chars().count();
    let mount_width = mount_width.min(
        usize::from(inner_width)
            .saturating_sub(7 + detail_width)
            .max(1),
    );
    let mount = fit_text(&short_mount(&disk.mount), mount_width);
    let bar_width = disk_bar_width(inner_width, mount_width, detail_width);

    Line::from(vec![
        Span::raw(" "),
        Span::styled(mount, Style::default().fg(theme::STORAGE)),
        Span::raw(" "),
        Span::styled("│", Style::default().fg(theme::BORDER)),
        Span::styled(
            progress_bar(disk.percent, bar_width),
            Style::default().fg(theme::STORAGE),
        ),
        Span::styled("│", Style::default().fg(theme::BORDER)),
        Span::raw(detail),
    ])
}

#[derive(Debug, Clone, Copy)]
struct DiskDetailWidths {
    percent: usize,
    used: usize,
    total: usize,
}

fn disk_detail_widths(disks: &[DiskSnapshot], max_lines: usize) -> DiskDetailWidths {
    let mut widths = DiskDetailWidths {
        percent: 2,
        used: 1,
        total: 1,
    };

    for disk in disks.iter().take(max_lines) {
        widths.percent = widths.percent.max(disk.percent.to_string().chars().count());
        widths.used = widths
            .used
            .max(compact_size_text(Some(disk.used_kib)).chars().count());
        widths.total = widths
            .total
            .max(compact_size_text(Some(disk.total_kib)).chars().count());
    }

    widths
}

fn disk_detail_text(
    percent: u16,
    used: Option<u64>,
    total: Option<u64>,
    widths: DiskDetailWidths,
) -> String {
    let used = compact_size_text(used);
    let total = compact_size_text(total);
    format!(
        " {:>percent_width$}% {used:>used_width$}/{total:>total_width$} ",
        percent,
        percent_width = widths.percent,
        used_width = widths.used,
        total_width = widths.total
    )
}

fn disk_bar_width(inner_width: u16, mount_width: usize, detail_width: usize) -> usize {
    usize::from(inner_width)
        .saturating_sub(1 + mount_width + 1 + 1 + 1 + detail_width + 2)
        .max(1)
}

fn fit_text(value: &str, width: usize) -> String {
    let char_count = value.chars().count();
    if char_count > width {
        let take = width.saturating_sub(1);
        format!("{}…", value.chars().take(take).collect::<String>())
    } else {
        format!("{value:<width$}")
    }
}

fn short_mount(mount: &str) -> String {
    if mount == "/" {
        "/".to_string()
    } else {
        mount
            .rsplit('/')
            .find(|part| !part.is_empty())
            .unwrap_or(mount)
            .chars()
            .take(12)
            .collect()
    }
}

fn kib_to_gib_short(kib: u64) -> String {
    format!("{:.1}G", kib as f64 / 1_048_576.0)
}

fn kib_to_compact(kib: u64) -> String {
    let gib = kib as f64 / 1_048_576.0;
    if gib >= 1024.0 {
        format!("{:.1}T", gib / 1024.0)
    } else {
        format!("{gib:.1}G")
    }
}

fn format_rate(bytes_per_sec: Option<f64>) -> String {
    let Some(rate) = bytes_per_sec else {
        return "sampling".to_string();
    };
    if rate >= 1_073_741_824.0 {
        format!("{:.1}GiB/s", rate / 1_073_741_824.0)
    } else if rate >= 1_048_576.0 {
        format!("{:.1}MiB/s", rate / 1_048_576.0)
    } else if rate >= 1024.0 {
        format!("{:.1}KiB/s", rate / 1024.0)
    } else {
        format!("{rate:.0}B/s")
    }
}

fn format_refresh_ms(ms: u64) -> String {
    format!("{ms}ms")
}

pub fn snapshot_text(state: &AppState) -> String {
    let mut out = String::new();
    let mode = match state.mode {
        Mode::Mock => "mock",
        Mode::Live => "live",
    };
    out.push_str(&format!(
        "{} | mode={mode} | generated={} | hosts={}\n",
        state.title,
        state
            .generated_at
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%dT%H:%M:%S%:z"),
        state.hosts.len()
    ));

    for (group, hosts) in grouped_hosts(&state.hosts) {
        out.push_str(&format!("\n[{group}]\n"));
        for host in hosts {
            out.push_str(&format!(
                "- {name} ({role}) status={status} cpu={cpu}% temp={temp} load={load} cores={cores} ram={ram}% {ram_detail} storage={storage}% {storage_detail} disks={disks} net=↓{rx}/↑{tx} host={hostname} kernel={kernel} uptime={uptime} last_seen={seen}\n",
                name = host.name,
                role = host.role,
                status = host.status.badge(),
                cpu = host.cpu_percent,
                temp = temperature_text(host.cpu_temperature_celsius),
                load = load_text(host),
                cores = host.cpu_cores.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
                ram = host.ram_percent,
                ram_detail = kib_pair(host.ram_used_kib, host.ram_total_kib),
                storage = host.storage_percent,
                storage_detail = kib_pair(host.storage_used_kib, host.storage_total_kib),
                disks = disk_snapshot_text(&host.disks),
                rx = format_rate(host.net_rx_bytes_per_sec),
                tx = format_rate(host.net_tx_bytes_per_sec),
                hostname = host.hostname.as_deref().unwrap_or("-"),
                kernel = short_kernel(host.kernel.as_deref()),
                uptime = format_uptime(host.uptime_seconds),
                seen = host.last_seen.with_timezone(&chrono::Local).format("%H:%M:%S%:z")
            ));
            for gpu in &host.gpus {
                let details = gpu_detail(gpu);
                out.push_str(&format!(
                    "  gpu={} id={} usage={} vram={} temp={}\n",
                    gpu.metrics.name, gpu.metrics.id, details[0], details[1], details[2]
                ));
            }
        }
    }

    out
}

fn disk_snapshot_text(disks: &[DiskSnapshot]) -> String {
    if disks.is_empty() {
        "-".to_string()
    } else {
        disks
            .iter()
            .map(|disk| {
                format!(
                    "{}:{}%:{}/{}",
                    disk.mount,
                    disk.percent,
                    kib_to_gib_short(disk.used_kib),
                    kib_to_gib_short(disk.total_kib)
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    }
}

fn grouped_hosts(hosts: &[HostSnapshot]) -> BTreeMap<String, Vec<&HostSnapshot>> {
    let mut groups: BTreeMap<String, Vec<&HostSnapshot>> = BTreeMap::new();
    for host in hosts {
        groups.entry(host.group.clone()).or_default().push(host);
    }
    groups
}

fn panel_block(title: impl Into<String>) -> Block<'static> {
    Block::default()
        .title(title.into())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::BORDER))
        .style(Style::default().bg(theme::PANEL).fg(theme::TEXT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentage_graph_height_matches_absolute_utilization() {
        for (percent, expected_dots) in [(0, 0), (3, 2), (50, 20), (100, 40)] {
            let lines = history_graph_lines(&[percent], theme::CPU, 5, 1);
            let dots: u32 = lines
                .iter()
                .flat_map(|line| &line.spans)
                .flat_map(|span| span.content.chars())
                .filter(|ch| ('\u{2800}'..='\u{28ff}').contains(ch))
                .map(|ch| (u32::from(ch) - 0x2800).count_ones())
                .sum();
            assert_eq!(dots, expected_dots, "{percent}% must use the 0..100 scale");
        }
    }

    #[test]
    fn zero_samples_stay_blank_next_to_busy_samples() {
        let graph = vertical_braille_graph(&[0.0, 100.0], 5, 1, 100.0);
        for row in graph {
            // Only the right-hand sample may light dots in this braille cell.
            assert_eq!(u32::from(row[0].glyph) - 0x2800, 0xb8);
        }
        let steady = vertical_braille_graph(&[50.0, 50.0], 5, 1, 100.0);
        let changing = vertical_braille_graph(&[0.0, 50.0], 5, 1, 100.0);
        for (steady_row, changing_row) in steady.iter().zip(changing) {
            let right_dots = |cell: &GraphCell| {
                if cell.active {
                    (u32::from(cell.glyph) - 0x2800) & 0xb8
                } else {
                    0
                }
            };
            assert_eq!(right_dots(&steady_row[0]), right_dots(&changing_row[0]));
        }
    }

    #[test]
    fn network_graph_is_linear_and_preserves_small_positive_samples() {
        let graph = vertical_braille_graph(&[512.0, 1024.0], 5, 1, 1024.0);
        let dots = |mask: u32| {
            graph
                .iter()
                .map(|row| {
                    if row[0].active {
                        ((u32::from(row[0].glyph) - 0x2800) & mask).count_ones()
                    } else {
                        0
                    }
                })
                .sum::<u32>()
        };
        assert_eq!(dots(0x47), 10, "half the throughput uses half the height");
        assert_eq!(dots(0xb8), 20, "the graph upper bound fills the height");
        let small = vertical_braille_graph(&[0.1, 1000.0], 5, 1, 1000.0);
        assert_eq!((u32::from(small[4][0].glyph) - 0x2800) & 0x47, 0x40);
        assert!(
            vertical_braille_graph(&[0.0], 5, 1, 1.0)
                .iter()
                .flatten()
                .all(|cell| !cell.active)
        );
        assert!(
            vertical_braille_graph(&[], 5, 1, 1.0)
                .iter()
                .flatten()
                .all(|cell| !cell.active)
        );
    }

    #[test]
    fn network_scale_and_current_rates_remain_visible_on_narrow_screens() {
        for (history, rx, tx, expected, details) in [
            (
                vec![512.0, 1024.0],
                Some(768.0),
                Some(256.0),
                "RX+TX max 1.0KiB/s",
                ["↓768B/s", "↑256B/s"],
            ),
            (
                vec![0.0],
                Some(0.0),
                Some(0.0),
                "RX+TX max 1B/s",
                ["↓0B/s", "↑0B/s"],
            ),
            (
                vec![],
                None,
                None,
                "RX+TX max N/A (sampling)",
                ["↓sampling", "↑sampling"],
            ),
        ] {
            let mut host = test_host_with_disks(vec![test_disk("/", 1.0, 2.0, 50)]);
            host.net_history = history;
            host.net_rx_bytes_per_sec = rx;
            host.net_tx_bytes_per_sec = tx;
            let state = AppState {
                title: "Test dashboard".to_string(),
                generated_at: chrono::Utc::now(),
                mode: Mode::Live,
                refresh_interval_ms: 1000,
                hosts: vec![host],
            };
            for width in [40, 60, 120] {
                let mut terminal =
                    ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 24)).unwrap();
                terminal
                    .draw(|frame| draw(frame, &Dashboard { state: &state }))
                    .unwrap();
                let text = terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>();
                assert!(text.contains(expected), "{width} columns: {text}");
                for detail in details.into_iter().chain(["disk"]) {
                    assert!(
                        text.contains(detail),
                        "{width} columns missing {detail}: {text}"
                    );
                }
            }
        }
    }

    #[test]
    fn overview_header_stays_minimal() {
        let detail = header_detail_text(6, 1_000);
        assert_eq!(
            detail,
            "6 hosts · refresh 1000ms · +/- 100ms · q/ctrl-c/esc exits"
        );
        assert!(!detail.contains("MODE"));
        assert!(!detail.contains("ok"));
        assert!(!detail.contains("attention"));
    }

    #[test]
    fn cpu_detail_shows_temperature_only_when_collected() {
        let with_temp = test_host_with_cpu_temp(Some(88.6));
        assert_eq!(cpu_detail(&with_temp), vec!["88.6°C", "16%"]);

        let without_temp = test_host_with_cpu_temp(None);
        assert_eq!(cpu_detail(&without_temp), vec!["16%"]);
    }

    #[test]
    fn disk_detail_columns_align_to_visible_card_maxima() {
        let disks = vec![
            test_disk("/", 0.1, 225.5, 0),
            test_disk("/mnt/tank", 3.9 * 1024.0, 12.7 * 1024.0, 31),
        ];
        let widths = disk_detail_widths(&disks, disks.len());

        assert_eq!(
            disk_detail_text(
                disks[0].percent,
                Some(disks[0].used_kib),
                Some(disks[0].total_kib),
                widths
            ),
            "  0% 0.1G/225.5G "
        );
        assert_eq!(
            disk_detail_text(
                disks[1].percent,
                Some(disks[1].used_kib),
                Some(disks[1].total_kib),
                widths
            ),
            " 31% 3.9T/ 12.7T "
        );
    }

    #[test]
    fn disk_mount_width_aligns_by_grid_column() {
        let mut hosts = vec![
            test_host_with_disks(vec![test_disk("/", 28.0, 38.0, 73)]),
            test_host_with_disks(vec![test_disk("/", 310.0, 900.0, 34)]),
            test_host_with_disks(vec![test_disk("tank", 3.9 * 1024.0, 12.7 * 1024.0, 31)]),
            test_host_with_disks(vec![test_disk("media", 1.4 * 1024.0, 10.0 * 1024.0, 14)]),
        ];
        hosts[0].name = "Node A".to_string();
        hosts[1].name = "Local".to_string();
        hosts[2].name = "Storage".to_string();
        hosts[3].name = "Node B".to_string();

        assert_eq!(column_disk_mount_widths(&hosts, 2), vec![4, 5]);
    }

    #[test]
    fn available_card_layout_spends_the_full_height_budget() {
        let layout = card_content_layout(22, 1, 0);
        let used_rows = 7
            + layout.cpu_graph_rows
            + layout.ram_graph_rows
            + layout.net_graph_rows
            + layout.disk_rows;
        assert_eq!(used_rows, 22);
        assert_eq!(layout.disk_rows, 1);
        assert_eq!(layout.cpu_graph_rows, layout.ram_graph_rows);
        assert!(layout.net_graph_rows >= 1);
    }

    #[test]
    fn multi_disk_card_preserves_mount_rows_before_graph_height() {
        let layout = card_content_layout(22, 8, 0);
        let used_rows = 7
            + layout.cpu_graph_rows
            + layout.ram_graph_rows
            + layout.net_graph_rows
            + layout.disk_rows;
        assert_eq!(used_rows, 22);
        assert_eq!(layout.disk_rows, 8);
        assert!(layout.cpu_graph_rows >= 2);
        assert!(layout.ram_graph_rows >= 2);
    }

    #[test]
    fn shared_card_layout_keeps_metric_rows_aligned() {
        let layout = card_content_layout(22, 8, 0);
        assert_eq!(layout.disk_rows, 8);
        assert!(layout.cpu_graph_rows.abs_diff(layout.ram_graph_rows) <= 1);
        assert!(layout.ram_graph_rows.abs_diff(layout.net_graph_rows) <= 1);
        assert!(layout.net_graph_rows >= 2);
    }

    #[test]
    fn metric_section_labels_do_not_include_trailing_spaces() {
        let line = section_line("cpu", &["12%".to_string()], theme::CPU, 32);
        assert_eq!(line.spans[1].content.as_ref(), "cpu");
        assert!(!line.spans[1].content.ends_with(' '));

        let rendered = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();
        assert!(rendered.starts_with("─cpu─"), "rendered: {rendered}");
    }

    #[test]
    fn disk_heavy_rows_get_height_before_extra_graph_space() {
        let rows = [
            RowLayoutInfo {
                start: 0,
                end: 2,
                disk_rows: 1,
                gpu_rows: 0,
            },
            RowLayoutInfo {
                start: 2,
                end: 4,
                disk_rows: 1,
                gpu_rows: 0,
            },
            RowLayoutInfo {
                start: 4,
                end: 6,
                disk_rows: 8,
                gpu_rows: 0,
            },
        ];
        let heights = disk_priority_row_heights(48, &rows);
        assert_eq!(heights.iter().sum::<u16>(), 48);
        assert!(heights[2] > heights[0]);
        assert!(heights[2] > heights[1]);
        let nas_inner_height = heights[2].saturating_sub(CARD_BORDER_ROWS);
        assert_eq!(card_content_layout(nas_inner_height, 8, 0).disk_rows, 8);
    }
    #[test]
    fn narrow_dashboard_renders_metrics_and_disk_details() {
        let disk = test_disk("long-mount-label", 225.5, 900.0, 25);
        let state = AppState {
            title: "Test dashboard".to_string(),
            generated_at: chrono::Utc::now(),
            mode: Mode::Mock,
            refresh_interval_ms: 1_000,
            hosts: vec![test_host_with_disks(vec![disk])],
        };
        for width in [40, 60, 79, 80] {
            let backend = ratatui::backend::TestBackend::new(width, 24);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            terminal
                .draw(|frame| draw(frame, &Dashboard { state: &state }))
                .unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(!text.contains("Terminal size too small"), "width={width}");
            for detail in ["cpu", "ram", "net", "disk", "25%", "225.5G/900.0G"] {
                assert!(
                    text.contains(detail),
                    "width={width}, missing {detail}: {text}"
                );
            }
        }
    }

    #[test]
    fn gpu_headers_do_not_join_horizontal_rules_to_the_center_separator() {
        let buffer = test_dashboard_buffer(vec![test_gpu_host(&["Card-A", "Card-B"])], 120, 40);
        let a = test_text_position(&buffer, "gpu 0");
        let b = test_text_position(&buffer, "gpu 1");
        assert_eq!(a.1, b.1);
        let row = (0..buffer.area.width)
            .map(|x| buffer[(x, a.1)].symbol())
            .collect::<String>();
        assert!(
            !row.contains('─'),
            "GPU title rules must not meet the central divider: {row}"
        );
        assert!(row.contains("gpu 0 · Card-A"), "{row}");
        assert!(row.contains("gpu 1 · Card-B"), "{row}");
        assert_eq!(buffer[(b.0 - 1, b.1)].symbol(), "│");
        test_text_position(&buffer, "─cpu─");
        test_text_position(&buffer, "─ram─");
    }

    #[test]
    fn gpu_pairs_share_a_row_only_when_the_card_is_wide() {
        let host = test_gpu_host(&["Card-A", "Card-B"]);
        let wide = test_dashboard_buffer(vec![host.clone()], 120, 40);
        let a = test_text_position(&wide, "Card-A");
        let b = test_text_position(&wide, "Card-B");
        assert_eq!(a.1, b.1, "wide cards should place GPUs side by side");
        assert!(b.0 > a.0 + 34);
        let narrow = test_dashboard_buffer(vec![host], 40, 32);
        let a = test_text_position(&narrow, "Card-A");
        let b = test_text_position(&narrow, "Card-B");
        assert!(b.1 > a.1, "narrow cards must stack GPUs");
    }

    #[test]
    fn gpu_pairing_switches_at_the_minimum_readable_cell_width() {
        for (width, paired) in [(74, false), (75, true), (76, true)] {
            let buffer =
                test_dashboard_buffer(vec![test_gpu_host(&["Card-A", "Card-B"])], width, 40);
            let a = test_text_position(&buffer, "gpu 0");
            let b = test_text_position(&buffer, "gpu 1");
            assert_eq!(a.1 == b.1, paired, "terminal width {width}");
            test_text_position(&buffer, "225.5G/900.0G");
        }
    }

    #[test]
    fn single_and_unpaired_final_gpus_keep_full_width_graphs() {
        for names in [vec!["Card-A"], vec!["Card-A", "Card-B", "Card-C"]] {
            let last_index = names.len() - 1;
            let buffer = test_dashboard_buffer(vec![test_gpu_host(&names)], 120, 48);
            let first = test_text_position(&buffer, "gpu 0");
            let last = test_text_position(&buffer, &format!("gpu {last_index}"));
            assert_eq!(first.0, last.0);
            if last_index > 0 {
                assert_eq!(test_text_position(&buffer, "gpu 1").1, first.1);
                assert!(last.1 > first.1);
            }
            let net_y = test_text_position(&buffer, "─net─").1;
            assert!(
                (last.1 + 2..net_y).any(|y| {
                    let cell = &buffer[(110, y)];
                    cell.fg == theme::GPU
                        && cell
                            .symbol()
                            .chars()
                            .any(|ch| ('\u{2801}'..='\u{28ff}').contains(&ch))
                }),
                "the final graph must reach the right edge of the full card"
            );
            test_text_position(&buffer, "225.5G/900.0G");
        }
    }

    #[test]
    fn gpu_count_does_not_shift_same_row_cpu_ram_network_or_disks() {
        for width in [210, 240] {
            let buffer = test_dashboard_buffer(
                vec![
                    test_gpu_host(&[]),
                    test_gpu_host(&["Card-A"]),
                    test_gpu_host(&["Card-B", "Card-C"]),
                ],
                width,
                48,
            );
            for section in ["─cpu─", "─ram─", "─net─", "─disk─"] {
                let positions = test_text_positions(&buffer, section);
                assert_eq!(positions.len(), 3, "{section} at width {width}");
                assert!(
                    positions
                        .iter()
                        .all(|position| position.1 == positions[0].1),
                    "{section} must align across hosts at width {width}: {positions:?}"
                );
            }
        }
    }

    #[test]
    fn incomplete_host_grid_row_uses_its_actual_wider_cards() {
        let hosts = vec![
            test_gpu_host(&[]),
            test_gpu_host(&[]),
            test_gpu_host(&[]),
            test_gpu_host(&["Card-A", "Card-B"]),
        ];
        let buffer = test_dashboard_buffer(hosts, 200, 64);
        assert_eq!(
            test_text_position(&buffer, "Card-A").1,
            test_text_position(&buffer, "Card-B").1
        );
        assert_eq!(test_text_positions(&buffer, "225.5G/900.0G").len(), 4);
    }

    #[test]
    fn compact_gpu_titles_preserve_indices_unicode_boundaries_and_full_snapshots() {
        let full = "NVIDIA RTX PRO 6000 Blackwell Max-Q Workstation Edition";
        let host = test_gpu_host(&[
            full,
            "显卡工作站超长型号显卡工作站超长型号显卡工作站超长型号",
        ]);
        let buffer = test_dashboard_buffer(vec![host.clone()], 75, 40);
        test_text_position(&buffer, "RTX PRO 6000");
        let a = test_text_position(&buffer, "gpu 0");
        let b = test_text_position(&buffer, "gpu 1");
        assert_eq!(a.1, b.1);
        assert_eq!(b.0 - a.0, 35);
        assert_eq!(buffer[(b.0 - 1, b.1)].symbol(), "│");
        assert!((b.0..buffer.area.width).any(|x| buffer[(x, b.1)].symbol() == "…"));
        let state = AppState {
            title: "Test".to_string(),
            generated_at: chrono::Utc::now(),
            mode: Mode::Live,
            refresh_interval_ms: 1000,
            hosts: vec![host],
        };
        assert!(snapshot_text(&state).contains(full));
    }

    #[test]
    fn paired_gpu_graphs_do_not_invent_zero_or_missing_utilization() {
        let mut host = test_gpu_host(&["Card-A", "Card-B"]);
        host.gpus[0].metrics.usage_percent = Some(0.0);
        host.gpus[0].history = vec![0];
        host.gpus[1].metrics.usage_percent = None;
        // A stale history must not be drawn when the current measurement is missing.
        host.gpus[1].history = vec![100];
        let buffer = test_dashboard_buffer(vec![host], 120, 40);
        let a = test_text_position(&buffer, "gpu 0");
        let b = test_text_position(&buffer, "gpu 1");
        assert_eq!(a.1, b.1);
        test_text_position(&buffer, "0% · 8.0G/24.0G · 62°C");
        test_text_position(&buffer, "N/A · 8.0G/24.0G · 62°C");
        assert!(!buffer.content.iter().any(|cell| {
            cell.fg == theme::GPU
                && cell
                    .symbol()
                    .chars()
                    .any(|ch| ('\u{2801}'..='\u{28ff}').contains(&ch))
        }));
    }

    #[test]
    fn gpu_cards_render_graphs_vram_and_unavailable_fields_without_hiding_disks() {
        let mut host = test_host_with_disks(vec![test_disk("/", 225.5, 900.0, 25)]);
        let metrics = crate::collectors::metrics_from_key_values(
            &crate::config::ServerConfig::local("local", "Local"),
            crate::model::HostSource::Local,
            "gpu_nvidia=GPU-a, 65, 8192, 24576, 62, NVIDIA RTX 4090\ngpu_drm=pci:0000:00:02.0|Intel Graphics||||\n",
        );
        host.gpus = metrics
            .gpus
            .into_iter()
            .enumerate()
            .map(|(i, metrics)| GpuSnapshot {
                history: if i == 0 { vec![10, 40, 65] } else { vec![] },
                metrics,
            })
            .collect();
        let state = AppState {
            title: "Test dashboard".to_string(),
            generated_at: chrono::Utc::now(),
            mode: Mode::Live,
            refresh_interval_ms: 1000,
            hosts: vec![host],
        };
        for (width, height) in [(40, 24), (60, 24), (100, 48)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| draw(frame, &Dashboard { state: &state }))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let text = buffer
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            for detail in [
                "RTX 4090",
                "Intel Graphics",
                "65%",
                "8.0G/24.0G",
                "62°C",
                "N/A",
                "cpu",
                "ram",
                "net",
                "disk",
                "225.5G/900.0G",
            ] {
                assert!(
                    text.contains(detail),
                    "{width}x{height} missing {detail}: {text}"
                );
            }
            assert_eq!(text.matches("gpu 0 · ").count(), 1, "{text}");
            assert_eq!(text.matches("gpu 1 · ").count(), 1, "{text}");
            assert!(
                buffer.content.iter().any(|cell| cell.fg == theme::GPU
                    && cell
                        .symbol()
                        .chars()
                        .any(|ch| ('\u{2801}'..='\u{28ff}').contains(&ch))),
                "GPU graph absent: {text}"
            );
        }
        let snapshot = snapshot_text(&state);
        assert!(
            snapshot.contains("gpu=NVIDIA RTX 4090 id=GPU-a usage=65% vram=8.0G/24.0G temp=62°C")
        );
        assert!(
            snapshot
                .contains("gpu=Intel Graphics id=pci:0000:00:02.0 usage=N/A vram=N/A/N/A temp=N/A")
        );
    }

    #[test]
    fn cramped_multi_host_grid_stays_inside_the_frame() {
        for host_count in [2, 6, 20] {
            let state = AppState {
                title: "Test dashboard".to_string(),
                generated_at: chrono::Utc::now(),
                mode: Mode::Mock,
                refresh_interval_ms: 1_000,
                hosts: vec![test_host_with_disks(vec![test_disk("/", 1.0, 2.0, 50)]); host_count],
            };
            let row_infos = row_layout_infos(&state.hosts, 1, 34);
            for height in [0, 1, 15] {
                let rows = disk_priority_row_areas(Rect::new(3, 6, 34, height), &row_infos);
                assert_eq!(rows.iter().map(|row| row.height).sum::<u16>(), height);
                assert!(rows.iter().all(|row| row.bottom() <= 6 + height));
            }
            let backend = ratatui::backend::TestBackend::new(40, 24);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            terminal
                .draw(|frame| draw(frame, &Dashboard { state: &state }))
                .unwrap();
        }
    }

    #[test]
    fn undersized_terminal_still_shows_size_warning() {
        let state = AppState {
            title: "Test dashboard".to_string(),
            generated_at: chrono::Utc::now(),
            mode: Mode::Mock,
            refresh_interval_ms: 1_000,
            hosts: vec![],
        };
        for (width, height) in [(39, 24), (40, 23)] {
            let backend = ratatui::backend::TestBackend::new(width, height);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            terminal
                .draw(|frame| draw(frame, &Dashboard { state: &state }))
                .unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(text.contains("Terminal size too small:"));
            assert!(text.contains("Width = 40 Height = 24"));
        }
    }

    fn test_gpu_host(names: &[&str]) -> HostSnapshot {
        let mut host = test_host_with_disks(vec![test_disk("/", 225.5, 900.0, 25)]);
        let payload = names
            .iter()
            .enumerate()
            .map(|(index, name)| format!("gpu_nvidia=GPU-{index}, 65, 8192, 24576, 62, {name}\n"))
            .collect::<String>();
        host.gpus = crate::collectors::metrics_from_key_values(
            &crate::config::ServerConfig::local("local", "Local"),
            crate::model::HostSource::Local,
            &payload,
        )
        .gpus
        .into_iter()
        .map(|metrics| GpuSnapshot {
            metrics,
            history: vec![65],
        })
        .collect();
        host
    }

    fn test_dashboard_buffer(
        hosts: Vec<HostSnapshot>,
        width: u16,
        height: u16,
    ) -> ratatui::buffer::Buffer {
        let state = AppState {
            title: "Test dashboard".to_string(),
            generated_at: chrono::Utc::now(),
            mode: Mode::Live,
            refresh_interval_ms: 1000,
            hosts,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, &Dashboard { state: &state }))
            .unwrap();
        terminal.backend().buffer().clone()
    }

    fn test_text_position(buffer: &ratatui::buffer::Buffer, text: &str) -> (u16, u16) {
        test_text_positions(buffer, text)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("missing {text}"))
    }

    fn test_text_positions(buffer: &ratatui::buffer::Buffer, text: &str) -> Vec<(u16, u16)> {
        let graphemes = Span::raw(text);
        let graphemes = graphemes
            .styled_graphemes(Style::default())
            .map(|g| g.symbol.to_string())
            .collect::<Vec<_>>();
        let width = Span::raw(text).width() as u16;
        let mut positions = Vec::new();
        if width == 0 || width > buffer.area.width {
            return positions;
        }
        for y in 0..buffer.area.height {
            for x in 0..=buffer.area.width.saturating_sub(width) {
                let mut offset = 0;
                if graphemes.iter().all(|symbol| {
                    let matched = buffer[(x + offset, y)].symbol() == symbol;
                    offset += Span::raw(symbol.as_str()).width() as u16;
                    matched
                }) {
                    positions.push((x, y));
                }
            }
        }
        positions
    }

    fn test_disk(mount: &str, used_gib: f64, total_gib: f64, percent: u16) -> DiskSnapshot {
        DiskSnapshot {
            mount: mount.to_string(),
            used_kib: (used_gib * 1_048_576.0).round() as u64,
            total_kib: (total_gib * 1_048_576.0).round() as u64,
            percent,
        }
    }

    fn test_host_with_disks(disks: Vec<DiskSnapshot>) -> HostSnapshot {
        let mut host = test_host_with_cpu_temp(None);
        host.disks = disks;
        host
    }

    fn test_host_with_cpu_temp(cpu_temperature_celsius: Option<f32>) -> HostSnapshot {
        HostSnapshot {
            id: "test".to_string(),
            name: "Test".to_string(),
            group: "Test".to_string(),
            role: "test".to_string(),
            status: theme::Status::Healthy,
            cpu_percent: 16,
            ram_percent: 0,
            storage_percent: 0,
            cpu_history: vec![],
            ram_history: vec![],
            storage_history: vec![],
            net_history: vec![],
            net_rx_bytes_per_sec: None,
            net_tx_bytes_per_sec: None,
            net_rx_total_bytes: None,
            net_tx_total_bytes: None,
            last_seen: chrono::Utc::now(),
            hostname: None,
            kernel: None,
            uptime_seconds: None,
            cpu_cores: Some(4),
            cpu_temperature_celsius,
            load_1m: Some(0.1),
            load_5m: Some(0.1),
            load_15m: Some(0.1),
            ram_used_kib: None,
            ram_total_kib: None,
            storage_used_kib: None,
            storage_total_kib: None,
            disks: vec![],
            gpus: vec![],
        }
    }
}

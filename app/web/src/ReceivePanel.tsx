import { useRef, useState } from "react";
import { Box, Button, Checkbox, LinearProgress, Stack, TextField, Typography } from "@mui/material";
import ArrowForwardRounded from "@mui/icons-material/ArrowForwardRounded";
import DownloadOutlined from "@mui/icons-material/DownloadOutlined";
import FolderOutlined from "@mui/icons-material/FolderOutlined";
import InboxOutlined from "@mui/icons-material/InboxOutlined";
import InsertDriveFileOutlined from "@mui/icons-material/InsertDriveFileOutlined";
import { msg } from "./messages";
import { BrowserDownload } from "./download";
import { Panel, type PanelProps } from "./Panel";
import { list, item } from "./theme";

export function ReceivePanel({ session, view, reset, showError, showNotice }: PanelProps) {
  const [peer, setPeer] = useState("");
  const [listing, setListing] = useState(false);
  const [saving, setSaving] = useState(false);
  const query = useRef(0);

  async function browse() {
    if (!session || !peer.trim()) return;
    reset();
    const version = ++query.current;
    setListing(true);
    try {
      await session.browse(peer);
    } catch (e) {
      if (version === query.current) showError(e);
    } finally {
      if (version === query.current) setListing(false);
    }
  }

  async function download() {
    if (!session) return;
    reset();
    setSaving(true);
    try {
      await session.download(new BrowserDownload());
      showNotice(msg.save_complete);
    } catch (e) {
      if (e instanceof Error && e.name === "AbortError") showNotice(msg.save_cancelled);
      else showError(e);
    } finally {
      setSaving(false);
    }
  }

  return (
    <Panel
      title={msg.receive}
      hint={msg.receive_hint}
      color="secondary"
      icon={<DownloadOutlined />}
    >
      <Stack
        component="form"
        direction="row"
        spacing={1}
        sx={{
          "@media(max-width: 380px)": { flexDirection: "column", "& button": { width: "100%" } },
        }}
        onSubmit={(e) => {
          e.preventDefault();
          void browse();
        }}
      >
        <TextField
          label={msg.peer_id}
          fullWidth
          autoComplete="off"
          slotProps={{ htmlInput: { spellCheck: false } }}
          placeholder={msg.paste_id}
          value={peer}
          disabled={saving}
          onChange={(e) => {
            query.current++;
            setListing(false);
            setPeer(e.target.value);
            session?.clearPeer();
            reset();
          }}
        />
        <Button
          type="submit"
          color="secondary"
          endIcon={<ArrowForwardRounded />}
          sx={{ flexShrink: 0, alignSelf: "center" }}
          disabled={!session || !peer.trim() || listing || saving}
        >
          {msg.browse}
        </Button>
      </Stack>
      {view && view.rows.length > 1 ? (
        <>
          <Box sx={list}>
            {view.rows.map((row) => (
              <Box
                component="label"
                key={row.id}
                sx={{
                  ...item,
                  pl: Math.min(row.depth, 6) * 1.75,
                  pr: 1.5,
                  fontWeight: row.folder ? 650 : 400,
                  cursor: saving ? "default" : "pointer",
                  "&:hover": { bgcolor: "action.hover" },
                }}
              >
                <Checkbox
                  color="secondary"
                  size="small"
                  checked={row.checked}
                  indeterminate={row.partial}
                  slotProps={{
                    input: { "aria-checked": row.partial ? "mixed" : row.checked },
                  }}
                  disabled={saving}
                  onChange={(e) => session?.select(row.id, e.target.checked)}
                />
                {row.id !== 0 &&
                  (row.folder ? (
                    <FolderOutlined fontSize="small" />
                  ) : (
                    <InsertDriveFileOutlined fontSize="small" />
                  ))}
                <Box component="bdi" sx={{ ml: row.id === 0 ? 0 : 1 }}>
                  {row.id === 0 ? msg.select_all : row.label}
                </Box>
              </Box>
            ))}
          </Box>
          {saving ? (
            <Stack
              direction="row"
              spacing={1.5}
              sx={{ alignItems: "center", justifyContent: "space-between" }}
            >
              <Typography role="status">
                {view.progress?.join(" / ") ?? msg.choosing_destination}
              </Typography>
              <Button variant="outlined" color="error" onClick={() => session?.cancel()}>
                {msg.cancel}
              </Button>
            </Stack>
          ) : (
            <Button
              color="secondary"
              startIcon={<DownloadOutlined />}
              disabled={!view.selected}
              onClick={() => void download()}
            >
              {msg.save_count(view.selected)}
            </Button>
          )}
        </>
      ) : (
        <Stack
          role="status"
          spacing={1.5}
          sx={{
            flex: 1,
            alignItems: "center",
            justifyContent: "center",
            textAlign: "center",
            color: "text.secondary",
            py: 3,
          }}
        >
          {listing ? (
            <LinearProgress color="secondary" sx={{ width: "65%" }} />
          ) : (
            <InboxOutlined sx={{ fontSize: 40, color: "#929bb5" }} />
          )}
          <Typography variant="body2">
            {listing ? msg.browsing : view?.rows.length ? msg.empty_list : msg.waiting}
          </Typography>
        </Stack>
      )}
    </Panel>
  );
}

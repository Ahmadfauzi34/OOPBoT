package app.oopbot.ui.files

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.oopbot.R
import app.oopbot.core.model.OopbotHome
import app.oopbot.host.FileEntry
import app.oopbot.host.FilesRootKind
import app.oopbot.ui.sidebar.FolderNames
import app.oopbot.ui.sidebar.rememberFolderNames
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import app.oopbot.workspace.FileTab

/** The root the Files tree browses: this workspace, OOPBoT's home, Termux's home, or shared storage. */
@Composable
internal fun RootPicker(kind: FilesRootKind, onSelect: (FilesRootKind) -> Unit) {
  val colors = oopbotColors
  Row(
    modifier = Modifier
      .fillMaxWidth()
      .padding(horizontal = OopbotTokens.Spacing.s12, vertical = OopbotTokens.Spacing.s4)
      .clip(CircleShape)
      .background(colors.surface1)
      .padding(OopbotTokens.Spacing.s4),
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s4),
  ) {
    for (option in FilesRootKind.entries) {
      val active = option == kind
      Box(
        modifier = Modifier
          .weight(1f)
          .height(32.dp)
          .clip(CircleShape)
          .background(if (active) colors.surface2 else Color.Transparent)
          .clickable { onSelect(option) }
          .semantics { selected = active },
        contentAlignment = Alignment.Center,
      ) {
        Text(
          text = stringResource(
            when (option) {
              FilesRootKind.Workspace -> R.string.files_root_workspace
              FilesRootKind.Oopbot -> R.string.files_root_oopbot
              FilesRootKind.Home -> R.string.files_root_home
              FilesRootKind.Shared -> R.string.files_root_shared
            },
          ),
          color = if (active) colors.foreground else colors.foregroundMuted,
          fontSize = OopbotTokens.FontSize.base,
          fontWeight = FontWeight.SemiBold,
          maxLines = 1,
        )
      }
    }
  }
}

/** [file]'s full path: under `~/.oopbot/`, `~/` for Termux home, `/sdcard/` for shared, else resolved. */
@Composable
internal fun rememberFullPath(file: FileTab): String = when (file.kind) {
  FilesRootKind.Oopbot -> "~/.oopbot/" + file.path
  FilesRootKind.Home -> "~/" + file.path
  FilesRootKind.Shared -> "/sdcard/" + file.path
  FilesRootKind.Workspace -> rememberFolderNames().absolutePath(file.cwd, file.path)
}

/** [entry]'s full path in [state]'s root: under `~/` or `/sdcard/`, else resolved by [names]. */
internal fun fullPath(state: FileExplorerState, names: FolderNames, entry: FileEntry): String = when (state.kind) {
  FilesRootKind.Oopbot -> "~/.oopbot/" + entry.path
  FilesRootKind.Home -> "~/" + entry.path
  FilesRootKind.Shared -> "/sdcard/" + entry.path
  FilesRootKind.Workspace -> names.absolutePath(state.root, entry.path)
}

/**
 * The root a workspace's explorer opens on: the pinned OOPBoT workspace opens on its home root, so the
 * `.md` files and `memori/` beside `workspace/` are visible at once; every other workspace on itself.
 */
internal fun defaultRootKind(folder: String?): FilesRootKind =
  if (folder != null && OopbotHome.isWorkspace(folder)) FilesRootKind.Oopbot else FilesRootKind.Workspace

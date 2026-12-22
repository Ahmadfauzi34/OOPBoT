package app.oopbot.ui.files

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import app.oopbot.R
import app.oopbot.host.FileEntry
import app.oopbot.ui.components.DialogConfirm
import app.oopbot.ui.components.DialogTextField
import app.oopbot.ui.components.OopbotDialog
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import java.text.DateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.launch

/**
 * [entry]'s long-press menu while [open], with the rename and properties dialogs it opens.
 *
 * The menu grows out of its anchor corner with a soft spring overshoot (Hyprland-style window
 * motion) and shrinks away on close instead of popping. Compose's animation clock follows the
 * system animator duration scale, so reduced-motion settings shorten or remove it.
 */
@Composable
internal fun EntryContextMenu(entry: FileEntry, actions: EntryActions, open: Boolean, onDismiss: () -> Unit) {
  var renaming by remember { mutableStateOf(false) }
  var showingProperties by remember { mutableStateOf(false) }
  var confirmingTrash by remember { mutableStateOf(false) }
  val progress = remember { Animatable(0f) }
  var closing by remember { mutableStateOf(false) }
  val scope = rememberCoroutineScope()
  LaunchedEffect(open) {
    if (open) {
      closing = false
      progress.snapTo(0f)
      progress.animateTo(
        targetValue = 1f,
        animationSpec = spring(dampingRatio = MENU_SPRING_DAMPING, stiffness = Spring.StiffnessMediumLow),
      )
    }
  }
  val close = {
    if (!closing) {
      closing = true
      scope.launch {
        progress.animateTo(targetValue = 0f, animationSpec = tween(MENU_CLOSE_MILLIS))
        onDismiss()
      }
    }
  }
  DropdownMenu(expanded = open, onDismissRequest = close) {
    Box {
      Column(
        modifier = Modifier.graphicsLayer {
          val motion = entryMenuMotion(progress.value)
          scaleX = motion.scale
          scaleY = motion.scale
          alpha = motion.alpha
          translationY = motion.risePx
          transformOrigin = TransformOrigin(0f, 0f)
        },
      ) {
        EntryMenuItem(
          label = stringResource(
            if (entry.isDirectory) R.string.files_new_folder_here else R.string.files_new_folder,
          ),
        ) {
          close()
          actions.createHere.onNewFolderHere(entry)
        }
        EntryMenuItem(
          label = stringResource(
            if (entry.isDirectory) R.string.files_new_file_here else R.string.files_new_file,
          ),
        ) {
          close()
          actions.createHere.onNewFileHere(entry)
        }
        EntryMenuItem(label = stringResource(R.string.files_rename)) {
          close()
          renaming = true
        }
        EntryMenuItem(label = stringResource(R.string.file_copy_path)) {
          close()
          actions.onCopyPath(entry)
        }
        BatchMenuItems(entry, actions.batch, close) { confirmingTrash = true }
        TransferMenuItems(entry, actions.transfer, close)
        EntryMenuItem(label = stringResource(R.string.files_properties)) {
          close()
          showingProperties = true
        }
      }
      if (closing) {
        // The shrinking menu must not take a second tap while it leaves.
        Box(
          modifier = Modifier
            .matchParentSize()
            .clickable(
              interactionSource = remember { MutableInteractionSource() },
              indication = null,
              onClick = {},
            ),
        )
      }
    }
  }
  EntryDialogs(
    entry = entry,
    actions = actions,
    renaming = renaming,
    confirmingTrash = confirmingTrash,
    showingProperties = showingProperties,
    onClose = {
      renaming = false
      confirmingTrash = false
      showingProperties = false
    },
  )
}

/** How the context menu is drawn at spring [progress]: 0 closed, 1 settled, above 1 overshooting. */
internal data class EntryMenuMotion(val scale: Float, val alpha: Float, val risePx: Float)

/** Scale grows past 1 while the spring overshoots; alpha and rise settle at 1 and never overshoot. */
internal fun entryMenuMotion(progress: Float): EntryMenuMotion {
  val settled = progress.coerceIn(0f, 1f)
  return EntryMenuMotion(
    scale = MENU_CLOSED_SCALE + (1f - MENU_CLOSED_SCALE) * progress,
    alpha = settled,
    risePx = (1f - settled) * MENU_RISE_PX,
  )
}

private const val MENU_CLOSED_SCALE = 0.82f
private const val MENU_RISE_PX = -12f
private const val MENU_SPRING_DAMPING = 0.62f
private const val MENU_CLOSE_MILLIS = 140

/** The dialogs [entry]'s menu opens: rename, trash confirmation, properties. */
@Composable
private fun EntryDialogs(
  entry: FileEntry,
  actions: EntryActions,
  renaming: Boolean,
  confirmingTrash: Boolean,
  showingProperties: Boolean,
  onClose: () -> Unit,
) {
  if (renaming) {
    RenameDialog(
      entry = entry,
      onDismiss = onClose,
      onRename = { name ->
        onClose()
        actions.onRename(entry, name)
      },
    )
  }
  if (confirmingTrash) {
    ConfirmDialog(
      title = stringResource(R.string.files_move_to_trash),
      body = stringResource(
        if (entry.isDirectory) R.string.files_trash_folder_note else R.string.files_trash_file_note,
        entry.name,
      ),
      confirmLabel = stringResource(R.string.files_move_to_trash),
      onDismiss = onClose,
      onConfirm = {
        onClose()
        actions.batch.onTrash(entry)
      },
    )
  }
  if (showingProperties) {
    PropertiesDialog(entry, actions.fullPath(entry), onClose)
  }
}

/** The batch items of [entry]'s menu: paste, select, cut, copy, move to trash (confirmed by the caller). */
@Composable
private fun BatchMenuItems(entry: FileEntry, batch: BatchActions, onDismiss: () -> Unit, onTrash: () -> Unit) {
  if (batch.canPaste) {
    EntryMenuItem(
      label = stringResource(
        if (entry.isDirectory) R.string.files_paste_here else R.string.files_paste,
      ),
    ) {
      onDismiss()
      batch.onPasteHere(entry)
    }
  }
  EntryMenuItem(label = stringResource(R.string.files_select)) {
    onDismiss()
    batch.onSelect(entry)
  }
  EntryMenuItem(label = stringResource(R.string.files_cut)) {
    onDismiss()
    batch.onCut(entry)
  }
  EntryMenuItem(label = stringResource(R.string.files_copy)) {
    onDismiss()
    batch.onCopy(entry)
  }
  EntryMenuItem(label = stringResource(R.string.files_move_to_trash)) {
    onDismiss()
    onTrash()
  }
}

@Composable
private fun EntryMenuItem(label: String, onClick: () -> Unit) {
  DropdownMenuItem(text = { Text(label) }, onClick = onClick)
}

/** The hint inside a new entry's empty name field. */
@Composable
internal fun NewEntryPlaceholder(isDirectory: Boolean) {
  Text(
    text = stringResource(
      if (isDirectory) R.string.files_folder_placeholder else R.string.files_file_placeholder,
    ),
    color = oopbotColors.foregroundExtraMuted,
    fontSize = OopbotTokens.FontSize.base,
  )
}

/** Renames [entry]: the field starts at its name, selected up to the extension so typing replaces the stem. */
@Composable
internal fun RenameDialog(entry: FileEntry, onDismiss: () -> Unit, onRename: (String) -> Unit) {
  val stem = entry.name.substringBeforeLast('.', entry.name).length
  var field by remember(entry.path) {
    mutableStateOf(TextFieldValue(entry.name, TextRange(0, stem)))
  }
  val name = field.text.trim()
  OopbotDialog(
    title = stringResource(R.string.files_rename),
    confirm = DialogConfirm(
      label = stringResource(R.string.files_rename),
      onClick = { onRename(name) },
      enabled = name.isNotEmpty() && name != entry.name,
    ),
    dismissLabel = stringResource(R.string.files_cancel),
    onDismiss = onDismiss,
    icon = R.drawable.ic_lucide_pencil,
  ) {
    DialogTextField(
      value = field,
      onValueChange = { field = it },
      keyboardOptions = KeyboardOptions(
        capitalization = KeyboardCapitalization.None,
        autoCorrectEnabled = false,
        imeAction = ImeAction.Done,
      ),
    )
  }
}

/** What the listing already knows about [entry] at [fullPath]: name, path, kind, size, modified. */
@Composable
internal fun PropertiesDialog(entry: FileEntry, fullPath: String, onDismiss: () -> Unit) {
  OopbotDialog(
    title = stringResource(R.string.files_properties),
    confirm = DialogConfirm(label = stringResource(R.string.files_close), onClick = onDismiss),
    dismissLabel = stringResource(R.string.files_cancel),
    onDismiss = onDismiss,
    icon = R.drawable.ic_lucide_info,
  ) {
    Column(modifier = Modifier.padding(top = OopbotTokens.Spacing.s12)) {
      PropertyRow(stringResource(R.string.files_property_name), entry.name)
      PropertyRow(stringResource(R.string.files_property_path), fullPath)
      PropertyRow(
        stringResource(R.string.files_property_kind),
        stringResource(if (entry.isDirectory) R.string.files_kind_folder else R.string.files_kind_file),
      )
      if (!entry.isDirectory) {
        PropertyRow(stringResource(R.string.files_property_size), formatSize(entry.size))
      }
      if (entry.modified > 0) {
        PropertyRow(stringResource(R.string.files_property_modified), formatModified(entry.modified))
      }
    }
  }
}

@Composable
private fun PropertyRow(label: String, value: String) {
  Row(modifier = Modifier.fillMaxWidth().padding(vertical = OopbotTokens.Spacing.s4)) {
    Text(
      text = label,
      modifier = Modifier.weight(1f),
      color = oopbotColors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.base,
      fontWeight = FontWeight.SemiBold,
    )
    Text(
      text = value,
      modifier = Modifier.weight(2f),
      color = oopbotColors.foreground,
      fontSize = OopbotTokens.FontSize.base,
    )
  }
}

/** [bytes] as a person reads it: exact under a kilobyte, one decimal above. */
internal fun formatSize(bytes: Long): String {
  if (bytes < 1024) return "$bytes B"
  val units = listOf("KB", "MB", "GB", "TB")
  var size = bytes.toDouble()
  var unit = -1
  while (size >= 1024 && unit < units.lastIndex) {
    size /= 1024
    unit++
  }
  return String.format(Locale.US, "%.1f %s", size, units[unit])
}

private fun formatModified(millis: Long): String =
  DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(millis))

/** Leaving/entering Android: share, open with, and download for a file; upload into its folder. */
@Composable
private fun TransferMenuItems(entry: FileEntry, transfer: TransferActions, onDismiss: () -> Unit) {
  if (!entry.isDirectory) {
    EntryMenuItem(label = stringResource(R.string.files_share)) {
      onDismiss()
      transfer.onShare(entry)
    }
    EntryMenuItem(label = stringResource(R.string.files_open_with)) {
      onDismiss()
      transfer.onOpenWith(entry)
    }
    EntryMenuItem(label = stringResource(R.string.files_download)) {
      onDismiss()
      transfer.onDownload(entry)
    }
  }
  EntryMenuItem(
    label = stringResource(
      if (entry.isDirectory) R.string.files_upload_here else R.string.files_upload,
    ),
  ) {
    onDismiss()
    transfer.onUploadHere(entry)
  }
}

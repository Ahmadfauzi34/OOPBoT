package app.oopbot.ui.files

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.DropdownMenu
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
import app.oopbot.R
import app.oopbot.host.FileEntry
import kotlinx.coroutines.launch

/**
 * [entry]'s long-press menu while [open], with the rename and properties dialogs it opens.
 */
@Composable
internal fun EntryContextMenu(entry: FileEntry, actions: EntryActions, open: Boolean, onDismiss: () -> Unit) {
  var renaming by remember { mutableStateOf(false) }
  var showingProperties by remember { mutableStateOf(false) }
  var confirmingTrash by remember { mutableStateOf(false) }
  HyprlandDropdownMenu(open = open, onDismiss = onDismiss) { close ->
    EntryMenuItems(
      entry = entry,
      actions = actions,
      close = close,
      onRename = { renaming = true },
      onTrashConfirm = { confirmingTrash = true },
      onProperties = { showingProperties = true },
    )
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

/**
 * A dropdown that grows out of its anchor corner with a soft spring overshoot (Hyprland-style
 * window motion) and shrinks away on close instead of popping. [content] receives the close
 * action that starts the shrink; taps are blocked while it leaves. Compose's animation clock
 * follows the system animator duration scale, so reduced-motion settings shorten or remove it.
 */
@Composable
private fun HyprlandDropdownMenu(open: Boolean, onDismiss: () -> Unit, content: @Composable (() -> Unit) -> Unit) {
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
        content(close)
      }
      if (closing) {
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
}

/** The items of [entry]'s menu; [close] starts the shrink-away before the action runs. */
@Composable
private fun EntryMenuItems(
  entry: FileEntry,
  actions: EntryActions,
  close: () -> Unit,
  onRename: () -> Unit,
  onTrashConfirm: () -> Unit,
  onProperties: () -> Unit,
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
    onRename()
  }
  EntryMenuItem(label = stringResource(R.string.file_copy_path)) {
    close()
    actions.onCopyPath(entry)
  }
  BatchMenuItems(entry, actions.batch, close) { onTrashConfirm() }
  TransferMenuItems(entry, actions.transfer, close)
  EntryMenuItem(label = stringResource(R.string.files_properties)) {
    close()
    onProperties()
  }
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
